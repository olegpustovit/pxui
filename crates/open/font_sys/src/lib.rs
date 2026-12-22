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
        fn CTFontCreateWithGraphicsFont(font:Ref,size:f64,matrix:Ref,attributes:Ref)->Ref;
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
    use std::fs::File;
    use std::io::{Read,Seek,SeekFrom};
    use std::os::unix::ffi::OsStrExt;
    use std::path::{Path,PathBuf};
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

    fn needed(cluster:&str)->impl Iterator<Item=u32> + '_ {
        cluster.chars().filter(|&c|c!='\u{200d}' && !('\u{fe00}'..='\u{fe0f}').contains(&c) && !('\u{e0100}'..='\u{e01ef}').contains(&c))
            .map(u32::from)
    }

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
        if !needed(cluster).all(|c|unsafe { FcCharSetHasChar(set,c) }!=0) { return None; }
        let path=PathBuf::from(OsStr::from_bytes(string(font,c"file")?.to_bytes()));
        (path.is_absolute() && !paint_graph_only(&path)).then_some(path)
    }

    /// Whether the file's colour glyphs exist only as a COLR version 1 paint graph, which Swash cannot draw (it would leave them blank).
    fn paint_graph_only(path:&Path)->bool {
        let read=||->std::io::Result<bool> {
            let mut file=File::open(path)?;
            let mut header=[0u8;12];
            file.read_exact(&mut header)?;
            let mut colr=None;
            for _ in 0..u16::from_be_bytes([header[4],header[5]]) {
                let mut record=[0u8;16];
                file.read_exact(&mut record)?;
                match &record[..4] {
                    b"CBDT"|b"sbix"=>return Ok(false),
                    b"COLR"=>colr=Some(u32::from_be_bytes([record[8],record[9],record[10],record[11]])),
                    _=>{}
                }
            }
            let Some(offset)=colr else { return Ok(false) };
            let mut table=[0u8;4];
            file.seek(SeekFrom::Start(offset.into()))?;
            file.read_exact(&mut table)?;
            // version, then the count of version 0 base glyphs
            Ok(table[..2]!=[0,0] && table[2..]==[0,0])
        };
        read().unwrap_or(true)
    }

    pub fn fallback_path(cluster:&str,locale:&str)->Option<PathBuf> {
        if needed(cluster).next().is_none() || unsafe { FcInit() }==0 { return None; }
        let set=CharSet(NonNull::new(unsafe { FcCharSetCreate() })?);
        let pattern=Pattern(NonNull::new(unsafe { FcPatternCreate() })?);
        let raw=pattern.0.as_ptr();
        let language=CString::new(locale).ok()?;
        for c in needed(cluster) { unsafe { FcCharSetAddChar(set.0.as_ptr(),c); } }
        // the pattern copies the strings and takes its own reference to the set
        unsafe {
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

#[cfg(all(test,any(target_os="macos",target_os="linux")))]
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
