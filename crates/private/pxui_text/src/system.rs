use cosmic_text::{AttrsOwned, BufferLine, Family, FontSystem, Weight, fontdb::Source};
use std::collections::HashSet;
use std::path::PathBuf;

/// System fonts are memory-mapped by fontdb, demand-paged by the OS and outside the `add_font` budget (`MAX_FONT_TOTAL_BYTES`). Their bounds:
/// at most 128 files, each at most `MAX_SYSTEM_FONT_FILE_BYTES` (256 MiB: the macOS colour-emoji collection is about 190 MB), and at most
/// `MAX_SYSTEM_MAPPED_BYTES` of address space mapped in all (1 GiB, a ceiling on mapped bytes, not resident memory). A file past either is
/// skipped (its text keeps its missing glyphs).
pub const MAX_SYSTEM_FONT_FILE_BYTES: u64 = 256 << 20;
pub const MAX_SYSTEM_MAPPED_BYTES: u64 = 1 << 30;

#[derive(Clone, Default)]
pub(crate) struct SystemFonts {
    pub paths:HashSet<PathBuf>,
    mapped:u64,
    failed:HashSet<String>,
    /// The emoji face's family and weight.
    emoji:Option<(String,Weight)>,
}

impl SystemFonts {
    pub fn resolve(&mut self,cluster:&str,fonts:&mut FontSystem)->bool {
        if self.failed.contains(cluster) { return false; }
        let loaded=font_sys::fallback_path(cluster,fonts.locale()).is_some_and(|path| {
            // shortcut: at most 128 mapped fallback files; revisit with a corpus exceeding that set.
            if self.paths.len()>=128 || self.paths.contains(&path) { return false; }
            let Ok(size)=std::fs::metadata(&path).map(|m|m.len()) else { return false; };
            if size>MAX_SYSTEM_FONT_FILE_BYTES || self.mapped.saturating_add(size)>MAX_SYSTEM_MAPPED_BYTES { return false; }
            self.paths.insert(path.clone());
            self.mapped+=size;
            let before=fonts.db().faces().count();
            fonts.db_mut().load_font_file(&path).is_ok() && fonts.db().faces().count()>before
        });
        if !loaded {
            // Bound negative caching; clearing only makes a later cold miss query the OS again.
            if self.failed.len()>=512 { self.failed.clear(); }
            if cluster.len()<=256 { self.failed.insert(cluster.into()); }
        }
        loaded
    }

    /// Finds the emoji face up front, so that no emoji met later adds a font and invalidates prepared text.
    pub fn find_emoji(&mut self,fonts:&mut FontSystem) {
        let known=self.paths.clone();
        if !self.resolve("😀",fonts) { return; }
        self.emoji=fonts.db().faces().find(|face|matches!(&face.source,Source::File(path)|Source::SharedFile(path,_) if !known.contains(path)))
            .and_then(|face|Some((face.families.first()?.0.clone(),face.weight)));
    }

    /// Emoji take the system's emoji face, also where a loaded font has a one-colour glyph of its own.
    pub fn mark_emoji(&self,line:&mut BufferLine) {
        let Some((family,weight))=&self.emoji else { return };
        if line.text().is_ascii() { return; }
        let mut list=None;
        let (mut inside,mut before)=(false,'\0');
        let mut chars=line.text().char_indices().peekable();
        while let Some((at,c))=chars.next() {
            let next=chars.peek().map_or('\0',|next|next.1);
            // joiners, selectors, the keycap and tags belong to the character before them
            if !matches!(c,'\u{200d}'|'\u{fe0f}'|'\u{20e3}'|'\u{e0020}'..='\u{e007f}') {
                inside=font_sys::emoji(c) && next!='\u{fe0e}' || matches!(next,'\u{fe0f}'|'\u{1f3fb}'..='\u{1f3ff}') || inside && before=='\u{200d}';
            }
            before=c;
            if !inside { continue; }
            let list=list.get_or_insert_with(|| {
                let mut list=line.attrs_list().clone();
                // Shaping compares a word only with spans: plain text beside an emoji needs one too.
                if list.spans_iter().next().is_none() { let plain=AttrsOwned::new(&list.defaults()); list.add_span(0..line.text().len(),&plain.as_attrs()); }
                list
            });
            let attrs=AttrsOwned::new(&list.get_span(at).family(Family::Name(family)).weight(*weight));
            list.add_span(at..at+c.len_utf8(),&attrs.as_attrs());
        }
        if let Some(list)=list { line.set_attrs_list(list); }
    }
}

pub(crate) fn missing<'a>(buffer:&'a cosmic_text::Buffer,seen:&HashSet<String>)->Option<&'a str> {
    buffer.layout_runs().flat_map(|run|run.glyphs.iter().filter(|g|g.glyph_id==0)
        .filter_map(move |g|run.text.get(g.start..g.end)))
        .find(|cluster|!cluster.is_empty() && !cluster.chars().all(char::is_control) && !seen.contains(*cluster))
}

/// Resolve every newly encountered missing cluster, then shape again with all newly mapped faces.
pub(crate) fn shape(buffer:&mut cosmic_text::Buffer,fonts:&mut FontSystem,system:&mut SystemFonts)->bool {
    let mut seen=HashSet::new();
    let mut changed=false;
    while let Some(cluster)=missing(buffer,&seen) {
        let cluster=cluster.to_owned();
        seen.insert(cluster.clone());
        if system.resolve(&cluster,fonts) {
            changed=true;
            for line in &mut buffer.lines { line.reset_shaping(); }
            buffer.shape_until_scroll(fonts,true);
        }
    }
    changed
}

#[cfg(all(test,any(target_os="macos",target_os="linux")))]
mod tests {
    use crate::{Text,Style,AtlasKind,PRAGMASEVKA};

    fn missing(text:&Text,key:u64)->usize {
        text.entries[&key].buf.layout_runs().flat_map(|run|run.glyphs.iter()).filter(|glyph|glyph.glyph_id==0).count()
    }

    #[test]
    fn system_fonts_past_the_mapped_cap_are_skipped() {
        let mut text=Text::new(&[PRAGMASEVKA]);
        assert!(text.enable_system_fonts());
        text.system.as_mut().unwrap().mapped=super::MAX_SYSTEM_MAPPED_BYTES;
        text.system.as_mut().unwrap().paths.clear();
        let style=Style { size:20.0,..Default::default() };
        text.layout(1,"漢字",&style,300.0);
        assert!(missing(&text,1)>0,"a file past the mapped-bytes cap is not mapped");
        assert!(text.system.as_ref().unwrap().paths.is_empty());
    }

    #[test]
    fn system_fonts_resolve_missing_scripts_and_retain_warm_shapes() {
        let mut text=Text::new(&[PRAGMASEVKA]);
        let style=Style { size:20.0,..Default::default() };
        text.layout(1,"漢字",&style,300.0);
        assert!(missing(&text,1)>0,"explicit-font constructor must stay deterministic");
        assert!(text.enable_system_fonts());
        let cases=["漢字","العربية","⌘⌥⇧","😀","👩‍💻","Ж"];
        for (i,source) in cases.into_iter().enumerate() {
            text.layout(i as u64+1,source,&style,300.0);
            assert_eq!(missing(&text,i as u64+1),0,"native fallback must shape {source:?}: {:?}",text.system.as_ref().unwrap().paths);
            let mut count=0;
            let mut color=false;
            text.glyphs(i as u64+1,(0.0,0.0),1.0,&mut |g| { count+=1; color|=g.atlas==AtlasKind::Color; });
            assert!(count>0,"fallback must also rasterize {source:?}: {:?} {:?}",text.system.as_ref().unwrap().paths,text.entries[&(i as u64+1)].buf.layout_runs().collect::<Vec<_>>());
            if source=="😀" || source=="👩‍💻" { assert!(color,"native emoji uses the colour atlas"); }
        }
        assert!(!text.system.as_ref().unwrap().paths.is_empty());
        let files=text.system.as_ref().unwrap().paths.len();
        let walks=text.glyph_walks();
        for _ in 0..4 {
            mem_sys::local_reset();
            assert!(text.enable_system_fonts(),"enabling again preserves caches");
            for (i,source) in cases.into_iter().enumerate() {
                text.layout(i as u64+1,source,&style,300.0);
                text.glyphs(i as u64+1,(0.0,0.0),1.0,&mut |_|{});
            }
            text.end_frame();
            assert_eq!(mem_sys::local_alloc_count(),0,"native fallback layouts and glyphs stay allocation-free when warm");
        }
        assert_eq!(text.glyph_walks(),walks);
        assert_eq!(text.system.as_ref().unwrap().paths.len(),files);
    }

    #[test]
    fn emoji_take_the_colour_face_over_a_loaded_fonts_own_glyphs() {
        let mut text=Text::new(&[PRAGMASEVKA]);
        assert!(text.enable_system_fonts());
        let generation=text.font_generation().clone();
        let plain=Style { size:20.0,..Default::default() };
        let bold=Style { weight:700,..plain };
        let mut colours=|key,source:&str,style:&Style| {
            text.layout(key,source,style,300.0);
            let mut found=(0,0);
            text.glyphs(key,(0.0,0.0),1.0,&mut |g|if g.atlas==AtlasKind::Color { found.0+=1 } else { found.1+=1 });
            found
        };
        // Pragmasevka draws the flag as two boxed letters and has a cross, a star and a heart of one colour
        for (i,(source,want)) in [("🇬🇧 English",(1,7)),("✅",(1,0)),("❌⭐⚡",(3,0)),("❤️",(1,0)),("❤",(0,1)),("⭐︎",(0,1)),("1️⃣ 1",(1,1)),("👩‍⚕️",(1,0)),("a☝🏽b",(1,2))].into_iter().enumerate() {
            for (j,style) in [&plain,&bold].into_iter().enumerate() {
                assert_eq!(colours((2*i+j) as u64+1,source,style),want,"{source} at weight {}",style.weight);
            }
        }
        // text that grows keeps the emoji of its earlier lines and marks the new ones
        assert_eq!(colours(99,"✅ a\n🇯🇵",&plain),(2,1));
        assert_eq!(colours(99,"✅ a\n🇯🇵 b\n❌",&plain),(3,2));
        assert!(std::sync::Arc::ptr_eq(&generation,text.font_generation()),"no emoji adds a font after the start");
    }

    #[test]
    fn unsupported_clusters_are_cached_and_negative_storage_is_bounded() {
        let mut text=Text::new(&[PRAGMASEVKA]);
        text.enable_system_fonts();
        let system=text.system.as_mut().unwrap();
        assert!(!system.resolve("\u{10ffff}",&mut text.g.fs));
        assert!(system.failed.contains("\u{10ffff}"));
        mem_sys::local_reset();
        for _ in 0..4 { assert!(!system.resolve("\u{10ffff}",&mut text.g.fs)); }
        assert_eq!(mem_sys::local_alloc_count(),0,"known unsupported clusters do not query the provider again");
        for i in 0..512 { system.failed.insert(format!("{i}")); }
        system.resolve("\u{10fffe}",&mut text.g.fs);
        assert!(system.failed.len()<=512);
    }

    #[test]
    fn system_only_shapers_bootstrap_a_real_font_before_shaping() {
        let mut text=Text::new(&[]);
        assert!(text.enable_system_fonts());
        let metrics=text.layout(1,"ABC 漢字 😀",&Style::default(),300.0);
        assert!(metrics.w>0.0 && metrics.lines==1);
        assert_eq!(missing(&text,1),0);
        let mut glyphs=0;
        text.glyphs(1,(0.0,0.0),1.0,&mut |_|glyphs+=1);
        assert!(glyphs>=6);
    }
}
