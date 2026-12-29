mod string_pool {
    include!("../src/ui_core/string_pool.rs");

    #[test]
    fn indexed_string_donors_match_full_search_across_clear_growth_swap_and_frame_changes() {
        let mut slots:Vec<[String;3]>=(0..64).map(|i| {
            std::array::from_fn(|field| {
                let mut buffer=String::with_capacity([0,8,11,14,16,31,63,128,300,520][(i+field)%10]);
                if i%3==0 {buffer.push_str("live café");}
                buffer
            })
        }).collect();
        let mut pool=EmptyStrings::default();
        pool.reserve(slots.capacity());
        assert!(!pool.active());
        let mut random=1u64;
        for step in 0..1000 {
            if step%200==199 {
                slots.push(std::array::from_fn(|_|String::new()));
                pool.reserve(slots.capacity());
            }
            random=random.wrapping_mul(6364136223846793005).wrapping_add(1);
            let own=(random>>32) as usize%slots.len();
            let field=Field::ALL[step%3];
            // the last one fits only the last capacity bucket (255 and past), which keeps several capacities
            let long="a label long enough for the shared last capacity bucket ".repeat(5);
            let text=["","x","café","small label","a moderately sized label","a much longer label that needs the retained large storage",&long[..270]][step%7];
            let cleared=(own+7)%slots.len();
            for field in Field::ALL {
                slots[cleared][field as usize].clear();
                pool.empty(field,cleared,slots[cleared][field as usize].capacity());
            }
            let capacity=slots[own][field as usize].capacity();
            let expected=slots.iter().enumerate().filter_map(|(i,slot)| {
                let buffer=&slot[field as usize];
                (i!=own && buffer.is_empty() && buffer.capacity()>=text.len() && (capacity<text.len() || buffer.capacity()<capacity)).then_some((i,buffer.capacity()))
            }).min_by_key(|entry|entry.1).map(|entry|entry.0);
            mem_sys::local_reset();
            if text.is_empty() {pool.empty(field,own,capacity);}
            else {
                if pool.rebuild(field) {
                    for (slot,value) in slots.iter().enumerate() {
                        let buffer=&value[field as usize];
                        if buffer.is_empty() {pool.empty(field,slot,buffer.capacity());}
                    }
                }
                let current=&slots;
                let empty_capacity=|slot:usize|{let buffer=&current[slot][field as usize];buffer.is_empty().then_some(buffer.capacity())};
                let donor=pool.donor(field,own,capacity,text.len(),&empty_capacity);
                assert!(!pool.rebuild(field),"the first donor query builds each field index once");
                // the best fit by capacity: any slot of that capacity serves
                let capacity_of=|slot:Option<usize>|slot.map(|slot|slots[slot][field as usize].capacity());
                assert_eq!(capacity_of(donor),capacity_of(expected),"step {step}, field {}",field as usize);
                assert!(donor.is_none_or(|d|d!=own && slots[d][field as usize].is_empty()));
                if let Some(donor)=donor {
                    let buffer=std::mem::take(&mut slots[donor][field as usize]);
                    let mut old=std::mem::replace(&mut slots[own][field as usize],buffer);
                    old.clear();
                    slots[donor][field as usize]=old;
                    pool.empty(field,donor,capacity);
                }
            }
            assert_eq!(mem_sys::local_alloc_count(),0,"index construction, updates and donor transfers reuse storage");
            // A genuinely new string size can grow storage; index maintenance itself must not.
            let buffer=&mut slots[own][field as usize];
            buffer.clear();buffer.push_str(text);
            for field in Field::ALL {
                let f=&pool.fields[field as usize];
                assert!(f.listed.len()>=slots.len() && f.listed.len()<=slots.capacity(),"links sized by retained slot capacity");
                // every listed slot sits in its capacity's bucket, whose bit is set
                for (slot,&listed) in f.listed.iter().enumerate() {
                    if listed==0 {continue;}
                    let b=listed.min(LAST);
                    assert!(f.bits[b/64]&(1<<(b%64))!=0);
                    let mut at=f.head[b];
                    while at!=NONE && at as usize!=slot { at=f.next[at as usize]; }
                    assert_eq!(at as usize,slot,"listed slot {slot} is in bucket {b}");
                }
            }
        }
    }
}

mod text_identity {
    include!("../src/ui_core/text_identity.rs");
}

#[cfg(test)]
mod text_identity_cases {
    use super::text_identity::lay_out_node;
    use pxui_text::{Style, Text};
    use pxui_types::Flags;

    #[test]
    fn retained_node_reuses_its_fingerprint_and_revalidates_stale_layouts() {
        let mut text=Text::new(&[pxui_text::PRAGMASEVKA]);
        let memo=std::cell::Cell::new(None);
        let style=Style { wrap: pxui_text::Wrap::Word, ..Style::default() };
        let (key,_)=lay_out_node(&mut text,&memo,Flags::FIT_TEXT_PIXEL,&style,0.0,"a label",&[],false).unwrap();
        memo.set(Some((key,7)));
        // Wrapping makes this width use a distinct layout from the natural one.
        let (next,_)=lay_out_node(&mut text,&memo,Flags::FIT_TEXT_PIXEL,&style,10.0,"a label",&[],false).unwrap();
        assert_eq!(next,pxui_text::layout_key(&style,10.0,7,&[]),"unchanged text must reuse the retained fingerprint, including across widths");
        text.layout(next,"a different label",&style,10.0);
        let (fresh,_)=lay_out_node(&mut text,&memo,Flags::FIT_TEXT_PIXEL,&style,10.0,"a label",&[],false).unwrap();
        assert_eq!(fresh,pxui_text::content_key(&style,10.0,"a label",&[]),"a stale layout must revalidate its text");
    }

    #[test]
    fn a_node_served_by_a_reusable_layout_keeps_its_fingerprint() {
        let mut text=Text::new(&[pxui_text::PRAGMASEVKA]);
        let style=Style::default();
        let natural=pxui_text::content_key(&style,0.0,"a label",&[]);
        text.layout(natural,"a label",&style,0.0);
        let memo=std::cell::Cell::new(None);
        let (key,_)=lay_out_node(&mut text,&memo,Flags::FIT_TEXT_PIXEL,&style,500.0,"a label",&[],false).unwrap();
        assert_eq!(key,natural,"a wider width is served by the natural layout");
        assert_eq!(memo.get(),Some((natural,pxui_text::text_hash("a label"))),"the node remembers the natural key and fingerprint");
        // the next frame takes the fingerprint from the memo instead of hashing the bytes: a marker one stays in the memo
        memo.set(Some((natural,7)));
        let (again,_)=lay_out_node(&mut text,&memo,Flags::FIT_TEXT_PIXEL,&style,500.0,"a label",&[],false).unwrap();
        assert_eq!((again,memo.get()),(natural,Some((natural,7))),"the memo's fingerprint was used, not a fresh hash");
    }

    #[test]
    fn a_draw_at_the_measured_width_is_served_by_the_measure_layout_without_shaping() {
        let mut text=Text::new(&[pxui_text::PRAGMASEVKA]);
        let style=Style { wrap: pxui_text::Wrap::Word, ..Style::default() };
        let memo=std::cell::Cell::new(None);
        let (key,m)=lay_out_node(&mut text,&memo,Flags::FIT_TEXT_PIXEL,&style,40.0,"1234567 plays",&[],false).unwrap();
        assert!(m.lines>1 && m.w<40.0);
        let layouts=text.layout_count();
        let (drawn,dm)=lay_out_node(&mut text,&memo,Flags::FIT_TEXT_PIXEL,&style,m.w,"1234567 plays",&[],false).unwrap();
        assert_eq!((drawn,dm,text.layout_count()),(key,m,layouts));
        assert_eq!(memo.get().map(|x|x.0),Some(key),"the memo keeps the layout");
        let (own,_)=lay_out_node(&mut text,&memo,Flags::FIT_TEXT_PIXEL,&style,m.w-1.0,"1234567 plays",&[],false).unwrap();
        assert_ne!(own,key);
        assert_eq!(text.layout_count(),layouts+1);
    }

    #[test]
    fn a_new_node_drawing_text_measured_elsewhere_hits_the_measure_layout_without_shaping() {
        let glyphs=|text:&mut Text,key:u64|{
            let mut rects=Vec::with_capacity(64);
            text.glyphs(key,(3.0,5.0),1.0,&mut |g|rects.push(g.rect));
            rects
        };
        let mut text=Text::new(&[pxui_text::PRAGMASEVKA]);
        let style=Style { wrap: pxui_text::Wrap::Word, ..Style::default() };
        let (value,w)=("1234567 plays",40.0);
        // measured as UiText::measure does: no node, no memo
        let key=pxui_text::content_key(&style,w,value,&[]);
        let m=text.layout(key,value,&style,w);
        assert!(m.lines>1 && m.w<w);
        let mut alone=Text::new(&[pxui_text::PRAGMASEVKA]);
        let at=pxui_text::content_key(&style,m.w,value,&[]);
        alone.layout(at,value,&style,m.w);
        let reference=glyphs(&mut alone,at);
        let layouts=text.layout_count();
        let memo=std::cell::Cell::new(None);
        mem_sys::local_reset();
        let (hit,hm)=lay_out_node(&mut text,&memo,Flags::FIT_TEXT_PIXEL,&style,m.w,value,&[],false).unwrap();
        assert_eq!(mem_sys::local_alloc_count(),0);
        assert_eq!((hit,hm,text.layout_count()),(key,m,layouts),"a fresh node at the measured width shapes nothing");
        assert_eq!(glyphs(&mut text,hit),reference,"identical glyphs");
        let fresh=std::cell::Cell::new(None);
        let (own,_)=lay_out_node(&mut text,&fresh,Flags::FIT_TEXT_PIXEL,&style,m.w-1.0,value,&[],false).unwrap();
        assert_ne!(own,key);
        assert_eq!(text.layout_count(),layouts+1,"a narrower draw lays out its own");
    }

    #[test]
    fn plain_label_remembers_its_layout_after_other_measures_displace_the_width_hint() {
        let mut text=Text::new(&[pxui_text::PRAGMASEVKA]);
        let style=Style { wrap:pxui_text::Wrap::None, ellipsis:pxui_text::Ellipsis::End, max_lines:1, ..Style::default() };
        let value="Session 30";
        let memo=std::cell::Cell::new(None);
        let measure=|text:&mut Text,width| {
            let key=pxui_text::content_key(&style,width,value,&[]);
            text.layout(key,value,&style,width);
            key
        };
        let measured=measure(&mut text,1200.0);
        let draw=|text:&mut Text|lay_out_node(text,&memo,Flags(0),&style,264.0,value,&[],false).unwrap();
        let first=draw(&mut text);
        assert_eq!(first.0,measured);
        measure(&mut text,24.0);
        measure(&mut text,36.0);
        let natural=pxui_text::content_key(&style,0.0,value,&[]);
        assert!(!text.recent_widths(natural).contains(&1200.0));
        let layouts=text.layout_count();
        assert_eq!(draw(&mut text),first);
        assert_eq!(text.layout_count(),layouts);
    }

    #[test]
    fn alternating_text_keeps_both_layouts_and_growing_text_moves_its_own() {
        let style=Style::default();
        // the second pair's longer text extends the shorter one, which moves the first layout once
        for (a,b) in [("Keep offline","Remove"),("Play","Playing")] {
            let mut text=Text::new(&[pxui_text::PRAGMASEVKA]);
            let memo=std::cell::Cell::new(None);
            let show=|text:&mut Text,value:&str| {
                let (key,_)=lay_out_node(text,&memo,Flags::FIT_TEXT_PIXEL,&style,0.0,value,&[],false).unwrap();
                text.end_frame();
                key
            };
            for value in [a,b,a] { show(&mut text,value); }
            let shaped=text.layout_count();
            mem_sys::local_reset();
            for value in [b,a,b,a] { show(&mut text,value); }
            assert_eq!((text.layout_count(),mem_sys::local_alloc_count()),(shaped,0),"{a} / {b}");
        }
        let mut text=Text::new(&[pxui_text::PRAGMASEVKA]);
        let memo=std::cell::Cell::new(None);
        let (short,_)=lay_out_node(&mut text,&memo,Flags::FIT_TEXT_PIXEL,&style,0.0,"typ",&[],false).unwrap();
        text.end_frame();
        let (long,_)=lay_out_node(&mut text,&memo,Flags::FIT_TEXT_PIXEL,&style,0.0,"typing",&[],false).unwrap();
        assert!(!text.has_layout(short) && text.has_layout(long),"appended text reuses the previous layout's storage");
    }

    #[test]
    fn retained_node_layout_validates_text_style_and_width() {
        let mut text=Text::new(&[pxui_text::PRAGMASEVKA]);
        let mut reference=Text::new(&[pxui_text::PRAGMASEVKA]);
        let memo=std::cell::Cell::new(None);
        let plain=Style::default();
        for (value,style,width) in [
            ("Alpha beta gamma",plain,200.0),
            ("Alpha beta gamma",plain,200.0),
            ("Alpha beta gamma",plain,35.0),
            ("Alpha beta gamma",plain,100.0),
            ("Changed text",plain,100.0),
            ("Changed text",Style { size:22.0,..plain },100.0),
            ("Changed text",Style { align:pxui_text::Align::Right,..plain },150.0),
            ("Changed text",plain,0.0),
        ] {
            let (_,got)=lay_out_node(&mut text,&memo,Flags::FIT_TEXT_PIXEL,&style,width,value,&[],false).unwrap();
            let key=pxui_text::layout_key(&style,width,pxui_text::text_hash(value),&[]);
            let want=reference.layout_spans(key,value,&style,width,&[]).unwrap();
            assert_eq!((got.w,got.h,got.baseline,got.lines),(want.w,want.h,want.baseline,want.lines));
        }
        let shaped=text.layout_count();
        mem_sys::local_reset();
        for _ in 0..8 { lay_out_node(&mut text,&memo,Flags::FIT_TEXT_PIXEL,&plain,200.0,"Changed text",&[],false).unwrap(); }
        assert_eq!(text.layout_count(),shaped);
        assert_eq!(mem_sys::local_alloc_count(),0);
    }

}
