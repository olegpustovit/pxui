//! Native font discovery. Paths come from the OS cascade; no directory scan or font registration.
use std::path::PathBuf;

pub const SUPPORTED: bool=cfg!(any(target_vendor="apple",target_os="linux"));

/// A local font covering a missing UTF-8 shaping cluster, selected for the user's locale.
/// The caller caches the result and maps the file through its existing font database.
pub fn fallback_path(cluster:&str,locale:&str)->Option<PathBuf> {
    if cluster.is_empty() { return None; }
    #[cfg(target_vendor="apple")]
    { apple::fallback_path(cluster,locale) }
    #[cfg(target_os="linux")]
    { linux::fallback_path(cluster,locale) }
    #[cfg(not(any(target_vendor="apple",target_os="linux")))]
    { let _=locale; None }
}

/// Whether the character is drawn as emoji without a variation selector (Unicode's Emoji_Presentation).
pub fn emoji(c:char)->bool {
    matches!(c,'\u{1f000}'..='\u{1faff}'
        |'\u{231a}'..='\u{231b}'|'\u{23e9}'..='\u{23ec}'|'\u{23f0}'|'\u{23f3}'|'\u{25fd}'..='\u{25fe}'|'\u{2614}'..='\u{2615}'
        |'\u{2648}'..='\u{2653}'|'\u{267f}'|'\u{2693}'|'\u{26a1}'|'\u{26aa}'..='\u{26ab}'|'\u{26bd}'..='\u{26be}'|'\u{26c4}'..='\u{26c5}'
        |'\u{26ce}'|'\u{26d4}'|'\u{26ea}'|'\u{26f2}'..='\u{26f3}'|'\u{26f5}'|'\u{26fa}'|'\u{26fd}'|'\u{2705}'|'\u{270a}'..='\u{270b}'
        |'\u{2728}'|'\u{274c}'|'\u{274e}'|'\u{2753}'..='\u{2755}'|'\u{2757}'|'\u{2795}'..='\u{2797}'|'\u{27b0}'|'\u{27bf}'
        |'\u{2b1b}'..='\u{2b1c}'|'\u{2b50}'|'\u{2b55}')
}

/// Whether the system keeps its emoji images in an encoding only it reads (iOS: `emjc`), so that `ColorFont` draws them all.
pub const PRIVATE_EMOJI: bool=cfg!(target_os="ios");

/// Where a drawn glyph's image lies from the pen, in pixels: `top` is up from the baseline.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Placement { pub left:i32,pub top:i32,pub width:u32,pub height:u32 }

/// The system's emoji face, for the images whose encoding only the system reads.
pub struct ColorFont {
    #[cfg(target_vendor="apple")]
    face:apple::ColorFace,
}

impl ColorFont {
    /// `glyphs`: how many the face in the caller's font database has. A system face of another count is another font, whose glyph
    /// numbers mean other emoji, and is refused.
    pub fn open(glyphs:u32)->Option<Self> {
        #[cfg(target_vendor="apple")]
        { apple::ColorFace::open(glyphs).map(|face|Self { face }) }
        #[cfg(not(target_vendor="apple"))]
        { let _=glyphs; None }
    }

    /// Draws the glyph at `size` pixels an em into `image` as straight-alpha sRGB, reusing its storage. The system keeps the decoded
    /// picture for the whole process: only a glyph's first draw, on any thread and at any size, is slow.
    pub fn draw(&self,glyph:u16,size:f32,image:&mut Vec<u8>)->Option<Placement> {
        #[cfg(target_vendor="apple")]
        { self.face.draw(glyph,size,image) }
        #[cfg(not(target_vendor="apple"))]
        { let _=(glyph,size,image); None }
    }
}

/// CoreText's ascent and descent in points of the face in `data` (font file bytes) at `size` points, for checks that compare a layout
/// with the system's; `None` when CoreText does not read the face.
pub fn ascent_descent(data:&[u8],size:f64)->Option<(f64,f64)> {
    #[cfg(target_vendor="apple")]
    { apple::ascent_descent(data,size) }
    #[cfg(not(target_vendor="apple"))]
    { let _=(data,size); None }
}

#[cfg(target_vendor="apple")]
mod apple {
    use std::ffi::c_void;
    use std::os::unix::ffi::OsStrExt;
    use std::path::PathBuf;
    use std::ptr::{self,NonNull};

    type Ref=*const c_void;
    #[repr(C)]
    struct Range { location:isize,length:isize }
    #[repr(C)]
    #[derive(Clone,Copy,Default)]
    struct Point { x:f64,y:f64 }
    #[repr(C)]
    #[derive(Clone,Copy,Default)]
    struct Rect { origin:Point,size:Point }

    #[link(name="CoreFoundation",kind="framework")]
    unsafe extern "C" {
        fn CFRelease(value:Ref);
        fn CFGetTypeID(value:Ref)->usize;
        fn CFURLGetTypeID()->usize;
        fn CFStringCreateWithBytes(alloc:Ref,bytes:*const u8,len:isize,encoding:u32,external:u8)->Ref;
        fn CFStringGetLength(value:Ref)->isize;
        fn CFURLGetFileSystemRepresentation(url:Ref,resolve:u8,buffer:*mut u8,capacity:isize)->u8;
        fn CFArrayGetCount(array:Ref)->isize;
        fn CFArrayGetValueAtIndex(array:Ref,index:isize)->Ref;
        fn CFArrayCreate(alloc:Ref,values:*const Ref,count:isize,callbacks:Ref)->Ref;
        fn CFCharacterSetIsLongCharacterMember(set:Ref,value:u32)->u8;
        fn CFCharacterSetCreateWithCharactersInString(alloc:Ref,string:Ref)->Ref;
        fn CFDictionaryCreate(alloc:Ref,keys:*const Ref,values:*const Ref,count:isize,key_callbacks:Ref,value_callbacks:Ref)->Ref;
        fn CFSetCreate(alloc:Ref,values:*const Ref,count:isize,callbacks:Ref)->Ref;
    }
    #[link(name="CoreGraphics",kind="framework")]
    unsafe extern "C" {
        fn CGDataProviderCreateWithData(info:*mut c_void,data:*const c_void,size:usize,release:Ref)->Ref;
        fn CGFontCreateWithDataProvider(provider:Ref)->Ref;
        fn CGColorSpaceCreateWithName(name:Ref)->Ref;
        fn CGBitmapContextCreate(data:*mut c_void,width:usize,height:usize,bits:usize,stride:usize,space:Ref,info:u32)->Ref;
        fn CGContextScaleCTM(context:Ref,x:f64,y:f64);
        static kCGColorSpaceSRGB:Ref;
    }
    #[link(name="CoreText",kind="framework")]
    unsafe extern "C" {
        fn CTFontCreateUIFontForLanguage(kind:u32,size:f64,language:Ref)->Ref;
        fn CTFontCreateForStringWithLanguage(font:Ref,string:Ref,range:Range,language:Ref)->Ref;
        fn CTFontCopyDefaultCascadeListForLanguages(font:Ref,languages:Ref)->Ref;
        fn CTFontCreateWithFontDescriptor(descriptor:Ref,size:f64,matrix:Ref)->Ref;
        fn CTFontCopyCharacterSet(font:Ref)->Ref;
        fn CTFontCopyAvailableTables(font:Ref,options:u32)->Ref;
        fn CTFontDescriptorCreateWithAttributes(attributes:Ref)->Ref;
        fn CTFontDescriptorCreateMatchingFontDescriptors(descriptor:Ref,mandatory:Ref)->Ref;
        fn CTFontCopyAttribute(font:Ref,attribute:Ref)->Ref;
        fn CTFontCreateWithName(name:Ref,size:f64,matrix:Ref)->Ref;
        fn CTFontCreateWithGraphicsFont(font:Ref,size:f64,matrix:Ref,attributes:Ref)->Ref;
        fn CTFontGetGlyphCount(font:Ref)->isize;
        fn CTFontGetBoundingRectsForGlyphs(font:Ref,orientation:u32,glyphs:*const u16,rects:*mut Rect,count:isize)->Rect;
        fn CTFontDrawGlyphs(font:Ref,glyphs:*const u16,positions:*const Point,count:usize,context:Ref);
        fn CTFontGetAscent(font:Ref)->f64;
        fn CTFontGetDescent(font:Ref)->f64;
        static kCTFontURLAttribute:Ref;
        static kCTFontCharacterSetAttribute:Ref;
    }

    struct Owned(NonNull<c_void>);
    impl Owned {
        fn new(value:Ref)->Option<Self> { NonNull::new(value.cast_mut()).map(Self) }
        fn raw(&self)->Ref { self.0.as_ptr() }
        fn string(value:&str)->Option<Self> {
            let length=isize::try_from(value.len()).ok()?;
            // CFString copies the borrowed UTF-8 before returning.
            Self::new(unsafe { CFStringCreateWithBytes(ptr::null(),value.as_ptr(),length,0x0800_0100,0) })
        }
    }
    impl Drop for Owned { fn drop(&mut self) { unsafe { CFRelease(self.raw()); } } }

    /// Larger glyphs than this fit no atlas.
    const MAX_SIDE:f64=2048.0;

    /// CoreText enlarges emoji in fonts under about 24 points, past their advances: every size is this one, scaled.
    const EM:f64=64.0;

    pub struct ColorFace { font:Owned,space:Owned }
    // SAFETY: CTFont and CGColorSpace are immutable, and CoreText and CoreGraphics allow their use from any thread.
    unsafe impl Send for ColorFace {}

    impl ColorFace {
        pub fn open(glyphs:u32)->Option<Self> {
            let name=Owned::string("AppleColorEmoji")?;
            let font=Owned::new(unsafe { CTFontCreateWithName(name.raw(),EM,ptr::null()) })?;
            if unsafe { CTFontGetGlyphCount(font.raw()) }!=glyphs as isize { return None; }
            Some(Self { font,space:Owned::new(unsafe { CGColorSpaceCreateWithName(kCGColorSpaceSRGB) })? })
        }

        pub fn draw(&self,glyph:u16,size:f32,image:&mut Vec<u8>)->Option<super::Placement> {
            if !(size>0.0 && size.is_finite()) { return None; }
            let scale=f64::from(size)/EM;
            let mut rect=Rect::default();
            unsafe { CTFontGetBoundingRectsForGlyphs(self.font.raw(),0,&glyph,&mut rect,1); }
            let (left,bottom)=((rect.origin.x*scale).floor(),(rect.origin.y*scale).floor());
            let (w,h)=(((rect.origin.x+rect.size.x)*scale).ceil()-left,((rect.origin.y+rect.size.y)*scale).ceil()-bottom);
            if !(w>0.0 && h>0.0 && w<=MAX_SIDE && h<=MAX_SIDE) { return None; }
            let (width,height)=(w as usize,h as usize);
            image.clear();
            image.resize(width*height*4,0);
            // premultiplied RGBA bytes, the layout CoreGraphics draws; the context borrows `image` and ends here
            let context=Owned::new(unsafe { CGBitmapContextCreate(image.as_mut_ptr().cast(),width,height,8,width*4,self.space.raw(),1) })?;
            unsafe {
                CGContextScaleCTM(context.raw(),scale,scale);
                CTFontDrawGlyphs(self.font.raw(),&glyph,&Point { x:-left/scale,y:-bottom/scale },1,context.raw());
            }
            drop(context);
            let mut ink=false;
            for pixel in image.chunks_exact_mut(4) {
                let alpha=u32::from(pixel[3]);
                ink|=alpha!=0;
                if alpha==0 || alpha==255 { continue; }
                for value in &mut pixel[..3] { *value=((u32::from(*value)*255+alpha/2)/alpha).min(255) as u8; }
            }
            // the face has a clear picture for a variation selector
            ink.then_some(super::Placement { left:left as i32,top:(bottom+h) as i32,width:width as u32,height:height as u32 })
        }
    }

    pub fn ascent_descent(data:&[u8],size:f64)->Option<(f64,f64)> {
        // the provider borrows `data` without a release callback; it and everything made from it are released before returning
        let provider=Owned::new(unsafe { CGDataProviderCreateWithData(ptr::null_mut(),data.as_ptr().cast(),data.len(),ptr::null()) })?;
        let graphics=Owned::new(unsafe { CGFontCreateWithDataProvider(provider.raw()) })?;
        let font=Owned::new(unsafe { CTFontCreateWithGraphicsFont(graphics.raw(),size,ptr::null(),ptr::null()) })?;
        Some(unsafe { (CTFontGetAscent(font.raw()),CTFontGetDescent(font.raw())) })
    }

    fn path(font:&Owned)->Option<PathBuf> {
        let tables=Owned::new(unsafe { CTFontCopyAvailableTables(font.raw(),0) })?;
        // Some system faces expose hvgl outlines; Swash needs an OpenType outline or bitmap table.
        let compatible=(0..unsafe { CFArrayGetCount(tables.raw()) }).any(|i| {
            let tag=unsafe { CFArrayGetValueAtIndex(tables.raw(),i) } as usize as u32;
            [u32::from_be_bytes(*b"glyf"),u32::from_be_bytes(*b"CFF "),u32::from_be_bytes(*b"CFF2"),u32::from_be_bytes(*b"sbix"),u32::from_be_bytes(*b"CBDT")].contains(&tag)
        });
        if !compatible { return None; }
        let url=Owned::new(unsafe { CTFontCopyAttribute(font.raw(),kCTFontURLAttribute) })?;
        if unsafe { CFGetTypeID(url.raw())!=CFURLGetTypeID() } { return None; }
        let mut path=[0u8;4096];
        if unsafe { CFURLGetFileSystemRepresentation(url.raw(),1,path.as_mut_ptr(),path.len() as isize) }==0 { return None; }
        let end=path.iter().position(|&b|b==0)?;
        let path=PathBuf::from(std::ffi::OsStr::from_bytes(&path[..end]));
        if !path.is_absolute() || path.file_stem().is_some_and(|name|name=="LastResort") { return None; }
        Some(path)
    }

    fn covers(font:&Owned,cluster:&str)->bool {
        let Some(set)=Owned::new(unsafe { CTFontCopyCharacterSet(font.raw()) }) else { return false };
        cluster.chars().filter(|&c|c!='\u{200d}' && !('\u{fe00}'..='\u{fe0f}').contains(&c)
            && !('\u{e0100}'..='\u{e01ef}').contains(&c))
            .all(|c|unsafe { CFCharacterSetIsLongCharacterMember(set.raw(),c as u32)!=0 })
    }

    fn select(descriptors:Ref,cluster:&str)->Option<PathBuf> {
        for i in 0..unsafe { CFArrayGetCount(descriptors) } {
            let descriptor=unsafe { CFArrayGetValueAtIndex(descriptors,i) };
            let Some(font)=Owned::new(unsafe { CTFontCreateWithFontDescriptor(descriptor,14.0,ptr::null()) }) else { continue };
            if covers(&font,cluster) { if let Some(path)=path(&font) { return Some(path); } }
        }
        None
    }

    pub fn fallback_path(cluster:&str,locale:&str)->Option<PathBuf> {
        let text=Owned::string(cluster)?;
        let language=Owned::string(locale)?;
        let base=Owned::new(unsafe { CTFontCreateUIFontForLanguage(2,14.0,language.raw()) })?;
        let font=Owned::new(unsafe { CTFontCreateForStringWithLanguage(base.raw(),text.raw(),Range { location:0,length:CFStringGetLength(text.raw()) },language.raw()) })?;
        if covers(&font,cluster) { if let Some(path)=path(&font) { return Some(path); } }
        let languages=Owned::new(unsafe { CFArrayCreate(ptr::null(),&language.raw(),1,ptr::null()) })?;
        let cascade=Owned::new(unsafe { CTFontCopyDefaultCascadeListForLanguages(base.raw(),languages.raw()) })?;
        if let Some(path)=select(cascade.raw(),cluster) { return Some(path); }
        // macOS 27 has PingFang, its first choice for Chinese, only with hvgl outlines, and the registry below no longer names other
        // faces. These come with every macOS. CTFontCreateWithName answers with another face when one is missing: the checks refuse it.
        let traditional=["zh-Hant","zh_Hant","zh-TW","zh_TW","zh-HK","zh_HK","zh-MO","zh_MO"].iter().any(|t|locale.starts_with(t));
        for name in if traditional { ["STHeitiTC-Light","HiraginoSansGB-W3","HiraginoSans-W3"] } else { ["HiraginoSansGB-W3","STHeitiSC-Light","HiraginoSans-W3"] } {
            let name=Owned::string(name)?;
            let Some(font)=Owned::new(unsafe { CTFontCreateWithName(name.raw(),14.0,ptr::null()) }) else { continue };
            if covers(&font,cluster) { if let Some(path)=path(&font) { return Some(path); } }
        }
        // Ask the OS font registry when the preferred cascade has no supported outline format.
        let charset=Owned::new(unsafe { CFCharacterSetCreateWithCharactersInString(ptr::null(),text.raw()) })?;
        let key=unsafe { kCTFontCharacterSetAttribute };
        let attributes=Owned::new(unsafe { CFDictionaryCreate(ptr::null(),&key,&charset.raw(),1,ptr::null(),ptr::null()) })?;
        let descriptor=Owned::new(unsafe { CTFontDescriptorCreateWithAttributes(attributes.raw()) })?;
        let mandatory=Owned::new(unsafe { CFSetCreate(ptr::null(),&key,1,ptr::null()) })?;
        let matches=Owned::new(unsafe { CTFontDescriptorCreateMatchingFontDescriptors(descriptor.raw(),mandatory.raw()) })?;
        select(matches.raw(),cluster)
    }
}

/// Fontconfig's sorted list for the user's sans-serif, the order every other Linux client falls back in.
#[cfg(target_os="linux")]
mod linux {
    use std::ffi::{CStr,CString,OsStr,c_char,c_int,c_void};
    use std::os::unix::ffi::OsStrExt;
    use std::path::PathBuf;
    use std::ptr::{self,NonNull};

    type Ref=*mut c_void;
    #[repr(C)]
    struct FontSet { count:c_int,capacity:c_int,fonts:*mut Ref }

    #[link(name="fontconfig")]
    unsafe extern "C" {
        fn FcInit()->c_int;
        fn FcPatternCreate()->Ref;
        fn FcPatternDestroy(pattern:Ref);
        fn FcPatternAddString(pattern:Ref,object:*const c_char,value:*const c_char)->c_int;
        fn FcPatternAddCharSet(pattern:Ref,object:*const c_char,value:Ref)->c_int;
        fn FcPatternGetString(pattern:Ref,object:*const c_char,index:c_int,value:*mut *const c_char)->c_int;
        fn FcPatternGetCharSet(pattern:Ref,object:*const c_char,index:c_int,value:*mut Ref)->c_int;
        fn FcCharSetCreate()->Ref;
        fn FcCharSetDestroy(set:Ref);
        fn FcCharSetAddChar(set:Ref,value:u32)->c_int;
        fn FcCharSetHasChar(set:Ref,value:u32)->c_int;
        fn FcConfigSubstitute(config:Ref,pattern:Ref,kind:c_int)->c_int;
        fn FcDefaultSubstitute(pattern:Ref);
        fn FcFontSort(config:Ref,pattern:Ref,trim:c_int,charset:*mut Ref,result:*mut c_int)->*mut FontSet;
        fn FcFontSetDestroy(set:*mut FontSet);
    }

    struct Pattern(NonNull<c_void>);
    impl Drop for Pattern { fn drop(&mut self) { unsafe { FcPatternDestroy(self.0.as_ptr()); } } }
    struct CharSet(NonNull<c_void>);
    impl Drop for CharSet { fn drop(&mut self) { unsafe { FcCharSetDestroy(self.0.as_ptr()); } } }
    struct Sorted(NonNull<FontSet>);
    impl Drop for Sorted { fn drop(&mut self) { unsafe { FcFontSetDestroy(self.0.as_ptr()); } } }

    /// Whether a font must have the character: joiners and variation selectors only steer shaping.
    fn needed(c:&char)->bool { !matches!(*c,'\u{200d}'|'\u{fe00}'..='\u{fe0f}'|'\u{e0100}'..='\u{e01ef}') }

    /// The pattern's string, borrowed until the pattern is destroyed.
    fn string(font:Ref,object:&CStr)->Option<&CStr> {
        let mut value=ptr::null();
        if unsafe { FcPatternGetString(font,object.as_ptr(),0,&mut value) }!=0 || value.is_null() { return None; }
        Some(unsafe { CStr::from_ptr(value) })
    }

    fn path(font:Ref,cluster:&str)->Option<PathBuf> {
        // Swash reads OpenType outlines and bitmaps; PCF and Type 1 files are in the same list.
        if !matches!(string(font,c"fontformat")?.to_bytes(),b"TrueType"|b"CFF") { return None; }
        let mut set=ptr::null_mut();
        if unsafe { FcPatternGetCharSet(font,c"charset".as_ptr(),0,&mut set) }!=0 || set.is_null() { return None; }
        if !cluster.chars().filter(needed).all(|c|unsafe { FcCharSetHasChar(set,u32::from(c)) }!=0) { return None; }
        let path=PathBuf::from(OsStr::from_bytes(string(font,c"file")?.to_bytes()));
        path.is_absolute().then_some(path)
    }

    /// Whether the cluster is drawn as emoji by default or asks for it with U+FE0F.
    fn emoji(cluster:&str)->bool { !cluster.contains('\u{fe0e}') && cluster.chars().any(|c|c=='\u{fe0f}' || super::emoji(c)) }

    pub fn fallback_path(cluster:&str,locale:&str)->Option<PathBuf> {
        if !cluster.chars().any(|c|needed(&c)) || unsafe { FcInit() }==0 { return None; }
        let set=CharSet(NonNull::new(unsafe { FcCharSetCreate() })?);
        let pattern=Pattern(NonNull::new(unsafe { FcPatternCreate() })?);
        let raw=pattern.0.as_ptr();
        let language=CString::new(locale).ok()?;
        for c in cluster.chars().filter(needed) { unsafe { FcCharSetAddChar(set.0.as_ptr(),u32::from(c)); } }
        // the pattern copies the strings and takes its own reference to the set
        unsafe {
            // the sans-serif order may list a monochrome symbol face before the colour one
            if emoji(cluster) { FcPatternAddString(raw,c"family".as_ptr(),c"emoji".as_ptr()); }
            FcPatternAddString(raw,c"family".as_ptr(),c"sans-serif".as_ptr());
            FcPatternAddString(raw,c"lang".as_ptr(),language.as_ptr());
            FcPatternAddCharSet(raw,c"charset".as_ptr(),set.0.as_ptr());
            FcConfigSubstitute(ptr::null_mut(),raw,0);
            FcDefaultSubstitute(raw);
        }
        let mut result=0;
        let sorted=Sorted(NonNull::new(unsafe { FcFontSort(ptr::null_mut(),raw,0,ptr::null_mut(),&mut result) })?);
        let fonts=unsafe { sorted.0.as_ref() };
        (0..usize::try_from(fonts.count).ok()?).find_map(|i|path(unsafe { *fonts.fonts.add(i) },cluster))
    }
}

#[cfg(all(test,any(target_vendor="apple",target_os="linux")))]
mod tests {
    #[test]
    fn native_cascade_returns_local_fonts_for_scripts_and_emoji() {
        for (cluster,locale) in [("漢","ja-JP"),("لا","ar"),("Ж","ru"),("⌘","en-US"),("😀","en-US"),("👩‍💻","en-US")] {
            let path=super::fallback_path(cluster,locale).expect("system cascade font");
            assert!(path.is_absolute() && path.is_file(),"{cluster}: {path:?}");
        }
        assert!(super::fallback_path("","en-US").is_none());
    }
}
