use std::{collections::{HashMap, HashSet}, ffi::{CStr,c_char}, fs::{self,File}, io, io::{BufReader,Read,Write}, path::{Component,Path,PathBuf}, ptr};
use md5::{Digest, Md5};
use zip::ZipArchive;
// Streamed extraction limits: large archives are processed on disk, not loaded wholesale into RAM.
const MAX_INPUT:u64=4*1024*1024*1024;
const MAX_OUTPUT:u64=4*1024*1024*1024;
const MAX_ENTRY:u64=4*1024*1024*1024;
const MAX_FILES:usize=100_000;
fn write_error(out:*mut c_char,cap:usize,msg:&str){if out.is_null()||cap==0{return}let b=msg.as_bytes();let n=b.len().min(cap-1);unsafe{ptr::copy_nonoverlapping(b.as_ptr(),out.cast::<u8>(),n);*out.add(n)=0;}}
pub fn extract_zip(input:&Path,output:&Path)->Result<(),String>{
 let meta=fs::metadata(input).map_err(|e|format!("Cannot read ZIP: {e}"))?;
 if meta.len()==0||meta.len()>MAX_INPUT{return Err("ZIP is empty or exceeds the 4 GB input limit.".into())}
 let file=File::open(input).map_err(|e|format!("Cannot open ZIP: {e}"))?;
 let mut archive=ZipArchive::new(file).map_err(|e|format!("Invalid or unsupported ZIP archive: {e}"))?;
 if archive.len()>MAX_FILES{return Err("ZIP contains too many entries.".into())}
 fs::create_dir_all(output).map_err(|e|format!("Cannot create output folder: {e}"))?;
 let mut seen=HashSet::new();let mut total=0u64;
 for i in 0..archive.len(){
  let mut entry=archive.by_index(i).map_err(|e|format!("Cannot read ZIP entry: {e}"))?;
  let rel=entry.enclosed_name().ok_or_else(||format!("Unsafe ZIP path rejected: {}",entry.name()))?.to_path_buf();
  if rel.as_os_str().is_empty(){continue}
  if rel.components().any(|c|!matches!(c,Component::Normal(_))){return Err(format!("Unsafe ZIP path rejected: {}",entry.name()))}
  if entry.unix_mode().is_some_and(|m|m&0o170000==0o120000){return Err(format!("Symbolic links are not extracted: {}",entry.name()))}
  if !seen.insert(rel.clone()){return Err(format!("Duplicate ZIP destination rejected: {}",entry.name()))}
  let dest=output.join(&rel);
  if entry.is_dir(){fs::create_dir_all(&dest).map_err(|e|format!("Cannot create folder: {e}"))?;continue}
  let declared=entry.size();
  if declared>MAX_ENTRY||declared>MAX_OUTPUT||total>MAX_OUTPUT-declared{return Err("Expanded ZIP data exceeds the configured safety limit.".into())}
  if let Some(parent)=dest.parent(){fs::create_dir_all(parent).map_err(|e|format!("Cannot create folder: {e}"))?}
  let mut out=File::create(&dest).map_err(|e|format!("Cannot create file: {e}"))?;
  let copied=io::copy(&mut entry,&mut out).map_err(|e|format!("Cannot extract {}: {e}",rel.display()))?;
  if copied!=declared||copied>MAX_ENTRY{return Err(format!("ZIP entry size mismatch or limit exceeded: {}",rel.display()))}
  total=total.checked_add(copied).ok_or("ZIP size counter overflow.")?;
  if total>MAX_OUTPUT{return Err("Expanded ZIP data exceeds the 2 GB safety limit.".into())}
 } Ok(())
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tangiextract_zip_extract(input:*const c_char,output:*const c_char,error:*mut c_char,cap:usize)->i32{
 if input.is_null()||output.is_null(){write_error(error,cap,"Invalid input or output path.");return 1}
 let i=unsafe{CStr::from_ptr(input)}.to_string_lossy();let o=unsafe{CStr::from_ptr(output)}.to_string_lossy();
 match extract_zip(Path::new(i.as_ref()),Path::new(o.as_ref())){Ok(())=>0,Err(e)=>{write_error(error,cap,&e);1}}
}
#[cfg(test)] mod tests{
 use super::*;use std::{io::Write,time::{SystemTime,UNIX_EPOCH}};use zip::{write::SimpleFileOptions,ZipWriter};
 #[test]fn extracts_zip_entry(){let n=SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();let root=std::env::temp_dir().join(format!("tangi-zip-{n}"));fs::create_dir_all(&root).unwrap();let input=root.join("sample.zip");let output=root.join("out");{let f=File::create(&input).unwrap();let mut w=ZipWriter::new(f);w.start_file("data/hello.txt",SimpleFileOptions::default()).unwrap();w.write_all(b"hello tangi").unwrap();w.finish().unwrap();}extract_zip(&input,&output).unwrap();assert_eq!(fs::read(output.join("data/hello.txt")).unwrap(),b"hello tangi");fs::remove_dir_all(root).unwrap();}
}
fn extract_tar_reader<R: Read>(reader: R, output: &Path) -> Result<(), String> {
    let mut archive = tar::Archive::new(reader);
    fs::create_dir_all(output).map_err(|e| format!("Cannot create output folder: {e}"))?;
    let entries = archive.entries().map_err(|e| format!("Invalid TAR archive: {e}"))?;
    let mut total = 0u64;
    let mut count = 0usize;
    for item in entries {
        let mut entry = item.map_err(|e| format!("Cannot read TAR entry: {e}"))?;
        count += 1;
        if count > MAX_FILES { return Err("Archive contains too many entries.".into()); }
        let path = entry.path().map_err(|e| format!("Invalid TAR path: {e}"))?.into_owned();
        if path.as_os_str().is_empty() { continue; }
        if path.is_absolute() || path.components().any(|c| !matches!(c, Component::Normal(_))) {
            return Err(format!("Unsafe TAR path rejected: {}", path.display()));
        }
        let kind = entry.header().entry_type();
        let destination = output.join(&path);
        if kind.is_dir() {
            fs::create_dir_all(&destination).map_err(|e| format!("Cannot create folder: {e}"))?;
            continue;
        }
        if !kind.is_file() { return Err(format!("Links and special TAR entries are not extracted: {}", path.display())); }
        let declared = entry.header().size().map_err(|e| format!("Invalid TAR entry size: {e}"))?;
        if declared > MAX_ENTRY || total > MAX_OUTPUT.saturating_sub(declared) {
            return Err("Expanded archive data exceeds the configured safety limit.".into());
        }
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Cannot create folder: {e}"))?;
        }
        let mut out = File::create(&destination).map_err(|e| format!("Cannot create file: {e}"))?;
        let copied = io::copy(&mut entry, &mut out).map_err(|e| format!("Cannot extract {}: {e}", path.display()))?;
        if copied != declared { return Err(format!("TAR entry size mismatch: {}", path.display())); }
        total = total.checked_add(copied).ok_or("Archive size counter overflow.")?;
    }
    Ok(())
}

pub fn extract_tar(input: &Path, output: &Path, compression: i32) -> Result<(), String> {
    let meta = fs::metadata(input).map_err(|e| format!("Cannot read archive: {e}"))?;
    if meta.len() == 0 || meta.len() > MAX_INPUT { return Err("Archive is empty or exceeds the 4 GB input limit.".into()); }
    let file = File::open(input).map_err(|e| format!("Cannot open archive: {e}"))?;
    let reader: Box<dyn Read> = match compression {
        0 => Box::new(file),
        1 => Box::new(flate2::read::GzDecoder::new(file)),
        2 => Box::new(bzip2::read::BzDecoder::new(file)),
        3 => Box::new(xz2::read::XzDecoder::new(file)),
        4 => Box::new(zstd::stream::Decoder::new(file).map_err(|e| format!("Invalid Zstandard stream: {e}"))?),
        5 => Box::new(lz4_flex::frame::FrameDecoder::new(file)),
        _ => return Err("Unknown TAR compression type.".into()),
    };
    extract_tar_reader(reader, output)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tangiextract_tar_extract(input: *const c_char, output: *const c_char, compression: i32, error: *mut c_char, cap: usize) -> i32 {
    if input.is_null() || output.is_null() { write_error(error, cap, "Invalid input or output path."); return 1; }
    let i = unsafe { CStr::from_ptr(input) }.to_string_lossy();
    let o = unsafe { CStr::from_ptr(output) }.to_string_lossy();
    match extract_tar(Path::new(i.as_ref()), Path::new(o.as_ref()), compression) {
        Ok(()) => 0,
        Err(e) => { write_error(error, cap, &e); 1 }
    }
}

fn safe_relative(raw: &str, label: &str) -> Result<std::path::PathBuf, String> {
    let normalized = raw.replace('\\', "/");
    let path = Path::new(&normalized);
    if path.as_os_str().is_empty() || path.is_absolute()
        || path.components().any(|c| !matches!(c, Component::Normal(_))) {
        return Err(format!("Unsafe {label} path rejected: {raw}"));
    }
    Ok(path.to_path_buf())
}

fn sevenz_error(message: String) -> sevenz_rust2::Error {
    sevenz_rust2::Error::Other(std::borrow::Cow::Owned(message))
}

pub fn extract_7z(input: &Path, output: &Path) -> Result<(), String> {
    let meta = fs::metadata(input).map_err(|e| format!("Cannot read 7Z: {e}"))?;
    if meta.len() == 0 || meta.len() > MAX_INPUT {
        return Err("7Z archive is empty or exceeds the 4 GB input limit.".into());
    }
    fs::create_dir_all(output).map_err(|e| format!("Cannot create output folder: {e}"))?;
    let root = output.to_path_buf();
    let mut count = 0usize;
    let mut total = 0u64;
    sevenz_rust2::decompress_file_with_extract_fn(input, output, |entry, reader, _library_path| {
        count += 1;
        if count > MAX_FILES {
            return Err(sevenz_error("Archive contains too many entries.".into()));
        }
        let relative = safe_relative(&entry.name, "7Z").map_err(sevenz_error)?;
        let destination = root.join(relative);
        if entry.is_directory {
            fs::create_dir_all(&destination).map_err(|e| sevenz_error(e.to_string()))?;
            return Ok(true);
        }
        if entry.size > MAX_ENTRY || total > MAX_OUTPUT.saturating_sub(entry.size) {
            return Err(sevenz_error("Expanded 7Z data exceeds the configured safety limit.".into()));
        }
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent).map_err(|e| sevenz_error(e.to_string()))?;
        }
        let mut file = File::create(&destination).map_err(|e| sevenz_error(e.to_string()))?;
        let copied = io::copy(&mut (&mut *reader).take(MAX_ENTRY + 1), &mut file)
            .map_err(|e| sevenz_error(e.to_string()))?;
        if copied != entry.size || copied > MAX_ENTRY {
            return Err(sevenz_error("7Z entry size mismatch or limit exceeded.".into()));
        }
        total = total.checked_add(copied)
            .ok_or_else(|| sevenz_error("7Z size counter overflow.".into()))?;
        Ok(true)
    }).map_err(|e| format!("Cannot extract 7Z archive: {e}"))
}



pub fn extract_cab(input: &Path, output: &Path) -> Result<(), String> {
    let meta = fs::metadata(input).map_err(|e| format!("Cannot read CAB: {e}"))?;
    if meta.len() == 0 || meta.len() > MAX_INPUT {
        return Err("CAB archive is empty or exceeds the 4 GB input limit.".into());
    }
    let file = File::open(input).map_err(|e| format!("Cannot open CAB: {e}"))?;
    let mut cabinet = cab::Cabinet::new(file).map_err(|e| format!("Invalid CAB archive: {e}"))?;
    fs::create_dir_all(output).map_err(|e| format!("Cannot create output folder: {e}"))?;
    let mut names = Vec::new();
    let mut seen = HashSet::new();
    let mut declared_total = 0u64;
    for folder in cabinet.folder_entries() {
        for entry in folder.file_entries() {
            let name = entry.name().to_string();
            let relative = safe_relative(&name, "CAB")?;
            if !seen.insert(relative.clone()) {
                return Err(format!("Duplicate CAB destination rejected: {}", relative.display()));
            }
            let size = u64::from(entry.uncompressed_size());
            if size > MAX_ENTRY || declared_total > MAX_OUTPUT.saturating_sub(size) {
                return Err("Expanded CAB data exceeds the configured safety limit.".into());
            }
            declared_total = declared_total.checked_add(size).ok_or("CAB size counter overflow.")?;
            names.push((name, relative, size));
            if names.len() > MAX_FILES {
                return Err("CAB archive contains too many entries.".into());
            }
        }
    }
    let mut total = 0u64;
    for (name, relative, declared) in names {
        let destination = output.join(&relative);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Cannot create CAB folder: {e}"))?;
        }
        let mut reader = cabinet.read_file(&name).map_err(|e| format!("Cannot read CAB entry {name}: {e}"))?;
        let mut out = File::create(&destination).map_err(|e| format!("Cannot create CAB file: {e}"))?;
        let copied = io::copy(&mut reader, &mut out).map_err(|e| format!("Cannot extract CAB entry {name}: {e}"))?;
        if copied != declared || copied > MAX_ENTRY || total > MAX_OUTPUT.saturating_sub(copied) {
            return Err(format!("CAB entry size mismatch or extraction limit exceeded: {name}"));
        }
        total = total.checked_add(copied).ok_or("CAB size counter overflow.")?;
    }
    Ok(())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tangiextract_cab_extract(input: *const c_char, output: *const c_char, error: *mut c_char, cap: usize) -> i32 {
    if input.is_null() || output.is_null() { write_error(error, cap, "Invalid input or output path."); return 1; }
    let i = unsafe { CStr::from_ptr(input) }.to_string_lossy();
    let o = unsafe { CStr::from_ptr(output) }.to_string_lossy();
    match extract_cab(Path::new(i.as_ref()), Path::new(o.as_ref())) {
        Ok(()) => 0,
        Err(e) => { write_error(error, cap, &e); 1 }
    }
}

// UnRAR license restriction: UnRAR source code may be used in software to handle
// RAR archives without limitations free of charge, but cannot be used to develop
// a RAR (WinRAR) compatible archiver or to re-create the proprietary RAR
// compression algorithm. See NOTICE for the full UnRAR license text.
pub fn extract_rar(input: &Path, output: &Path) -> Result<(), String> {
    let meta = fs::metadata(input).map_err(|e| format!("Cannot read RAR: {e}"))?;
    if meta.len() == 0 || meta.len() > MAX_INPUT {
        return Err("RAR archive is empty or exceeds the 4 GB input limit.".into());
    }
    fs::create_dir_all(output).map_err(|e| format!("Cannot create output folder: {e}"))?;
    let mut archive = unrar::Archive::new(input)
        .open_for_processing()
        .map_err(|e| format!("Cannot open RAR archive: {e}"))?;
    let mut count = 0usize;
    let mut total = 0u64;
    let mut seen = HashSet::new();

    loop {
        let next = archive.read_header().map_err(|e| format!("Cannot read RAR header: {e}"))?;
        let Some(mut current) = next else { break };
        let entry = current.entry().clone();
        count += 1;
        if count > MAX_FILES {
            return Err("RAR archive contains too many entries.".into());
        }
        if entry.is_encrypted() {
            return Err(format!("Encrypted RAR entries are not supported without a password: {}", entry.filename.display()));
        }
        if entry.is_split() {
            return Err("Multi-volume or split RAR entries are not supported yet.".into());
        }
        let relative = safe_relative(&entry.filename.to_string_lossy(), "RAR")?;
        if !seen.insert(relative.clone()) {
            return Err(format!("Duplicate RAR destination rejected: {}", relative.display()));
        }
        // Unix-mode attributes encode symlink file types in the high bits.
        if entry.file_attr & 0o170000 == 0o120000 {
            return Err(format!("RAR symbolic links are not extracted: {}", relative.display()));
        }
        let destination = output.join(&relative);
        if entry.is_directory() {
            fs::create_dir_all(&destination).map_err(|e| format!("Cannot create RAR folder: {e}"))?;
            archive = current.skip().map_err(|e| format!("Cannot skip RAR directory: {e}"))?;
            continue;
        }
        let unpacked_size = entry.unpacked_size;
        if unpacked_size > MAX_ENTRY || total > MAX_OUTPUT.saturating_sub(unpacked_size) {
            return Err("Expanded RAR data exceeds the configured safety limit.".into());
        }
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Cannot create RAR folder: {e}"))?;
        }
        archive = current.extract_to(&destination)
            .map_err(|e| format!("Cannot extract RAR entry {}: {e}", relative.display()))?;
        total = total.checked_add(unpacked_size)
            .ok_or("RAR size counter overflow.")?;
    }
    Ok(())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tangiextract_rar_extract(input: *const c_char, output: *const c_char, error: *mut c_char, cap: usize) -> i32 {
    if input.is_null() || output.is_null() { write_error(error, cap, "Invalid input or output path."); return 1; }
    let i = unsafe { CStr::from_ptr(input) }.to_string_lossy();
    let o = unsafe { CStr::from_ptr(output) }.to_string_lossy();
    match extract_rar(Path::new(i.as_ref()), Path::new(o.as_ref())) {
        Ok(()) => 0,
        Err(e) => { write_error(error, cap, &e); 1 }
    }
}

pub fn extract_stream(input: &Path, output: &Path, kind: i32) -> Result<(), String> {
    let meta = fs::metadata(input).map_err(|e| format!("Cannot read compressed file: {e}"))?;
    if meta.len() == 0 || meta.len() > MAX_INPUT {
        return Err("Compressed file is empty or exceeds the 4 GB input limit.".into());
    }
    let file = File::open(input).map_err(|e| format!("Cannot open compressed file: {e}"))?;
    let reader: Box<dyn Read> = match kind {
        1 => Box::new(flate2::read::GzDecoder::new(file)),
        2 => Box::new(bzip2::read::BzDecoder::new(file)),
        3 => Box::new(xz2::read::XzDecoder::new(file)),
        4 => Box::new(zstd::stream::Decoder::new(file).map_err(|e| format!("Invalid Zstandard stream: {e}"))?),
        5 => Box::new(lz4_flex::frame::FrameDecoder::new(file)),
        _ => return Err("Unknown compression stream type.".into()),
    };
    if let Some(parent) = output.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Cannot create output folder: {e}"))?;
    }
    let mut out = File::create(output).map_err(|e| format!("Cannot create output file: {e}"))?;
    let copied = io::copy(&mut reader.take(MAX_OUTPUT + 1), &mut out)
        .map_err(|e| format!("Cannot decompress stream: {e}"))?;
    if copied > MAX_OUTPUT {
        let _ = fs::remove_file(output);
        return Err("Expanded compressed data exceeds the 2 GB safety limit.".into());
    }
    Ok(())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tangiextract_7z_extract(input: *const c_char, output: *const c_char, error: *mut c_char, cap: usize) -> i32 {
    if input.is_null() || output.is_null() { write_error(error, cap, "Invalid input or output path."); return 1; }
    let i = unsafe { CStr::from_ptr(input) }.to_string_lossy();
    let o = unsafe { CStr::from_ptr(output) }.to_string_lossy();
    match extract_7z(Path::new(i.as_ref()), Path::new(o.as_ref())) {
        Ok(()) => 0,
        Err(e) => { write_error(error, cap, &e); 1 }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tangiextract_stream_extract(input: *const c_char, output: *const c_char, kind: i32, error: *mut c_char, cap: usize) -> i32 {
    if input.is_null() || output.is_null() { write_error(error, cap, "Invalid input or output path."); return 1; }
    let i = unsafe { CStr::from_ptr(input) }.to_string_lossy();
    let o = unsafe { CStr::from_ptr(output) }.to_string_lossy();
    match extract_stream(Path::new(i.as_ref()), Path::new(o.as_ref()), kind) {
        Ok(()) => 0,
        Err(e) => { write_error(error, cap, &e); 1 }
    }
}



/// Convert an Inno destination template into a relative extraction path.
/// Inno destinations commonly begin with a root constant such as {app};
/// preserve that root as a named directory instead of writing outside output.
/// Detect GOG Galaxy's hashed payload layout (tmp/aa/bb/<32-hex-md5>).
/// Raw chunks are not usable game files; never report them as a successful extraction.
fn is_gog_galaxy_chunk_path(path: &std::path::Path) -> bool {
    let parts: Vec<String> = path.components()
        .filter_map(|part| match part {
            Component::Normal(value) => Some(value.to_string_lossy().to_ascii_lowercase()),
            _ => None,
        })
        .collect();
    if parts.len() < 4 || parts[0] != "tmp" {
        return false;
    }
    let is_hex_pair = |value: &str| value.len() == 2 && value.bytes().all(|b| b.is_ascii_hexdigit());
    let hash = parts.last().map(String::as_str).unwrap_or_default();
    parts[parts.len() - 3..parts.len() - 1].iter().all(|part| is_hex_pair(part))
        && hash.len() == 32
        && hash.bytes().all(|b| b.is_ascii_hexdigit())
}

fn inno_destination_relative(raw: &str) -> Result<std::path::PathBuf, String> {
    let normalized = raw.replace('\\', "/");
    if normalized.starts_with('/')
        || normalized.as_bytes().get(1) == Some(&b':')
    {
        return Err(format!("Unsafe Inno Setup absolute destination rejected: {raw}"));
    }
    let mapped = normalized
        .split('/')
        .map(|component| {
            if component.starts_with('{') && component.ends_with('}') && component.len() > 2 {
                &component[1..component.len() - 1]
            } else {
                component
            }
        })
        .collect::<Vec<_>>()
        .join("/");
    safe_relative(&mapped, "Inno Setup")
}

#[derive(Clone, Debug)]
struct GogPart {
    index: usize,
    md5: [u8;16],
    compressed: u64,
    expanded: u64,
}
#[derive(Clone, Debug)]
struct GogFile {
    path: PathBuf,
    md5: [u8;16],
    count: usize,
    parts: Vec<GogPart>,
}
fn gog_call(code: &str, names: &[&str]) -> Option<Vec<String>> {
    let open=code.find('(')?;
    if !names.iter().any(|n| code[..open].trim().eq_ignore_ascii_case(n)) { return None; }
    let b=code.as_bytes(); let mut i=open+1; let mut out=Vec::new();
    loop {
        while i<b.len() && b[i].is_ascii_whitespace(){i+=1;}
        if i>=b.len() || b[i]==b')' { break; }
        let mut v=String::new();
        if b[i]==b'\'' {
            i+=1; let mut closed=false;
            while i<b.len(){
                if b[i]==b'\'' {
                    if i+1<b.len() && b[i+1]==b'\'' {v.push('\'');i+=2;}
                    else {i+=1;closed=true;break;}
                } else {let ch=code[i..].chars().next()?;v.push(ch);i+=ch.len_utf8();}
            }
            if !closed{return None;}
        } else {
            let begin=i;
            while i<b.len() && b[i]!=b',' && b[i]!=b')' {i+=1;}
            v=code[begin..i].trim().to_string();
        }
        out.push(v);
        while i<b.len() && b[i].is_ascii_whitespace(){i+=1;}
        if i<b.len() && b[i]==b',' {i+=1;continue;}
        if i<b.len() && b[i]==b')' {break;}
        return None;
    }
    Some(out)
}
fn gog_md5(value:&str)->Result<[u8;16],String>{
    if value.len()!=32 || !value.bytes().all(|b|b.is_ascii_hexdigit()){
        return Err(format!("Invalid GOG Galaxy MD5 checksum: {value}"));
    }
    let mut out=[0u8;16];
    for (i,v) in out.iter_mut().enumerate(){
        *v=u8::from_str_radix(&value[i*2..i*2+2],16)
            .map_err(|_|format!("Invalid GOG Galaxy MD5 checksum: {value}"))?;
    }
    Ok(out)
}
fn read_gog_metadata(input:&Path, expected:usize)->Result<(Vec<GogFile>,HashMap<usize,(usize,usize)>),String>{
    let file=File::open(input).map_err(|e|format!("Cannot open Inno installer metadata: {e}"))?;
    let map=unsafe{memmap2::MmapOptions::new().map(&file)}
        .map_err(|e|format!("Cannot map Inno installer metadata: {e}"))?;
    let parsed=innospect::InnoInstaller::from_bytes(&map)
        .map_err(|e|format!("Cannot parse GOG Galaxy reconstruction metadata: {e}"))?;
    if parsed.files().len()!=expected{
        return Err(format!("Inno parsers disagree on the file table ({} vs {}). Refusing unsafe reconstruction.",parsed.files().len(),expected));
    }
    let mut groups:Vec<GogFile>=Vec::new(); let mut active:Option<usize>=None;
    for (index,entry) in parsed.files().iter().enumerate(){
        let cond=&entry.item.conditions;
        if let Some(args)=gog_call(&cond.before_install,&["before_install","before_install_dependency"]){
            if active.is_some(){return Err("GOG Galaxy metadata begins a new file before the previous file's parts finish.".into());}
            if args.len()<3{return Err("Incomplete GOG Galaxy BeforeInstall metadata.".into());}
            let path=safe_relative(&args[1],"GOG Galaxy")?;
            let count:usize=args[2].parse().map_err(|_|format!("Invalid GOG Galaxy part count: {}",args[2]))?;
            if count==0 || count>MAX_FILES{return Err("Invalid GOG Galaxy part count.".into());}
            groups.push(GogFile{path,md5:gog_md5(&args[0])?,count,parts:Vec::with_capacity(count.min(4096))});
            active=Some(groups.len()-1);
        }
        if let Some(args)=gog_call(&cond.after_install,&["after_install","after_install_dependency"]){
            let gi=active.ok_or("GOG Galaxy part has no matching BeforeInstall record.")?;
            if args.len()<3{return Err("Incomplete GOG Galaxy AfterInstall metadata.".into());}
            let compressed:u64=args[1].parse().map_err(|_|format!("Invalid compressed GOG part size: {}",args[1]))?;
            let expanded:u64=args[2].parse().map_err(|_|format!("Invalid expanded GOG part size: {}",args[2]))?;
            if compressed==0 || expanded>MAX_ENTRY{return Err("GOG Galaxy part exceeds extraction limits.".into());}
            groups[gi].parts.push(GogPart{index,md5:gog_md5(&args[0])?,compressed,expanded});
            if groups[gi].parts.len()>groups[gi].count{return Err("GOG Galaxy file has more parts than declared.".into());}
            if groups[gi].parts.len()==groups[gi].count{active=None;}
        } else if active.is_some() {
            return Err("GOG Galaxy parts are not contiguous in the installer file table.".into());
        }
    }
    if active.is_some(){return Err("GOG Galaxy file is missing declared parts.".into());}
    if groups.is_empty(){return Err("Galaxy chunk paths were found, but no reconstruction callbacks were found.".into());}
    let mut map=HashMap::new();
    for (gi,g) in groups.iter().enumerate(){
        if g.parts.len()!=g.count{return Err(format!("{} declares {} parts but contains {}.",g.path.display(),g.count,g.parts.len()));}
        for (pi,p) in g.parts.iter().enumerate(){
            if pi>0 && p.index!=g.parts[pi-1].index+1{return Err("GOG Galaxy parts are not consecutive; refusing to reorder them.".into());}
            map.insert(p.index,(gi,pi));
        }
    }
    Ok((groups,map))
}
/// Extract Inno entries and rebuild GOG Galaxy files from their installer callback metadata.
fn extract_inno_opened(
    installer:&mut inno::Inno<io::BufReader<File>>,
    input:&Path,
    output:&Path,
    progress:Option<extern "C" fn(u64,u64,*mut std::ffi::c_void)>,
    context:*mut std::ffi::c_void,
)->Result<(),String>{
    let has_galaxy=installer.file_entries().iter().any(|e|{
        e.destination().is_some_and(|d|inno_destination_relative(d).is_ok_and(|p|is_gog_galaxy_chunk_path(&p)))
    });
    let (groups,part_map)=if has_galaxy{read_gog_metadata(input,installer.file_entries().len())?}
        else{(Vec::new(),HashMap::new())};
    let mut files=installer.streaming_files(|entry|{
        entry.file().destination().is_some_and(|d|inno_destination_relative(d).is_ok())
    });
    let total=files.len() as u64;
    if total==0{return Err("The Inno Setup header contains no extractable file entries.".into());}
    fs::create_dir_all(output).map_err(|e|format!("Cannot create output folder: {e}"))?;
    let mut done=0u64; let mut written=0u64;
    let mut active:Option<(usize,PathBuf,PathBuf,io::BufWriter<File>,Md5,u64)>=None;
    while let Some(item)=files.next(){
        let (entry,mut reader)=item.map_err(|e|format!("Cannot read Inno file entry: {e}"))?;
        let Some(dest)=entry.file().destination() else{continue};
        let rel=inno_destination_relative(dest)?;
        if let Some((gi,pi))=part_map.get(&entry.index()).copied(){
            let group=&groups[gi]; let part=&group.parts[pi];
            if pi==0{
                if active.is_some(){return Err("Overlapping GOG Galaxy file reconstruction groups.".into());}
                let target=output.join(&group.path);
                if let Some(parent)=target.parent(){fs::create_dir_all(parent).map_err(|e|format!("Cannot create GOG output folder: {e}"))?;}
                let temp=target.with_file_name(format!(".tangiextract-gog-{gi}.part"));
                let f=File::create(&temp).map_err(|e|format!("Cannot create GOG output: {e}"))?;
                active=Some((gi,target,temp,io::BufWriter::with_capacity(256*1024,f),Md5::new(),0));
            }
            let Some((active_index,_,_,writer,whole_hash,total_file))=active.as_mut() else{return Err("GOG reconstruction state was lost.".into());};
            if *active_index!=gi{return Err("GOG parts arrived in an unexpected order.".into());}
            let mut decoder=flate2::read::ZlibDecoder::new(reader);
            let mut part_hash=Md5::new(); let mut part_bytes=0u64; let mut buf=[0u8;256*1024];
            loop{
                let n=decoder.read(&mut buf).map_err(|e|format!("Cannot decompress GOG part {}: {e}",pi+1))?;
                if n==0{break;}
                part_bytes=part_bytes.checked_add(n as u64).ok_or("GOG part size overflow.")?;
                if part_bytes>part.expanded || *total_file>MAX_ENTRY.saturating_sub(n as u64) || written>MAX_OUTPUT.saturating_sub(n as u64){
                    return Err("Reconstructed GOG file exceeds extraction limits.".into());
                }
                writer.write_all(&buf[..n]).map_err(|e|format!("Cannot write GOG file: {e}"))?;
                part_hash.update(&buf[..n]); whole_hash.update(&buf[..n]);
                *total_file+=n as u64; written+=n as u64;
            }
            let compressed=decoder.total_in();
            let mut trailing=Vec::new();
            decoder.into_inner().read_to_end(&mut trailing).map_err(|e|format!("Cannot finish GOG part: {e}"))?;
            if !trailing.is_empty() || compressed!=part.compressed{
                return Err(format!("GOG part {} compressed size mismatch (expected {}, read {}).",pi+1,part.compressed,compressed+trailing.len() as u64));
            }
            if part_bytes!=part.expanded{return Err(format!("GOG part {} expanded to {} bytes; expected {}.",pi+1,part_bytes,part.expanded));}
            let actual:[u8;16]=part_hash.finalize().into();
            if actual!=part.md5{return Err(format!("GOG part {} failed its MD5 checksum.",pi+1));}
            if pi+1==group.count{
                let Some((_,target,temp,mut writer,whole_hash,size))=active.take() else{return Err("GOG output state missing at finalization.".into());};
                writer.flush().map_err(|e|format!("Cannot flush GOG output: {e}"))?; drop(writer);
                let actual:[u8;16]=whole_hash.finalize().into();
                if actual!=group.md5{let _=fs::remove_file(&temp);return Err(format!("Reconstructed GOG file {} failed its MD5 checksum.",group.path.display()));}
                if size>MAX_ENTRY{let _=fs::remove_file(&temp);return Err("Reconstructed GOG file exceeds per-file size limit.".into());}
                fs::rename(&temp,&target).map_err(|e|format!("Cannot publish GOG file: {e}"))?;
            }
        }else{
            if is_gog_galaxy_chunk_path(&rel){return Err(format!("Galaxy chunk {} has no reconstruction metadata.",rel.display()));}
            let target=output.join(&rel);
            if let Some(parent)=target.parent(){fs::create_dir_all(parent).map_err(|e|format!("Cannot create folder: {e}"))?;}
            let temp=target.with_file_name(format!(".tangiextract-{done}-{}.part",target.file_name().unwrap_or_default().to_string_lossy()));
            let f=File::create(&temp).map_err(|e|format!("Cannot create {}: {e}",temp.display()))?;
            let mut writer=io::BufWriter::with_capacity(256*1024,f);
            let count=match io::copy(&mut reader.take(MAX_ENTRY+1),&mut writer){Ok(n)=>n,Err(e)=>{let _=fs::remove_file(&temp);return Err(format!("Cannot extract {}: {e}",rel.display()));}};
            if count>MAX_ENTRY || written>MAX_OUTPUT.saturating_sub(count){let _=fs::remove_file(&temp);return Err("Expanded Inno data exceeds extraction limits.".into());}
            writer.flush().map_err(|e|format!("Cannot finish {}: {e}",temp.display()))?;
            let f=writer.into_inner().map_err(|e|format!("Cannot finish {}: {}",temp.display(),e.into_error()))?;drop(f);
            written=written.checked_add(count).ok_or("Inno extraction size overflow.")?;
            fs::rename(&temp,&target).map_err(|e|format!("Cannot publish {}: {e}",rel.display()))?;
        }
        done+=1;
        if let Some(cb)=progress{if done%128==0||done==total{cb(done,total,context);}}
    }
    if active.is_some(){return Err("Inno extraction ended before all GOG Galaxy files were reconstructed.".into());}
    if done==0{return Err("The Inno Setup installer contained no extractable files.".into());}
    Ok(())
}

/// Extended format engine for archive, disk-image, document and installer
/// containers not handled by the dedicated, already-tested extraction paths.
pub fn extract_extended(input: &Path, output: &Path) -> Result<(), String> {
    use exav_unpack::{detect, walk, Budget, Limits, Member};
    use exav_unpack::source::BlockCache;

    let meta = fs::metadata(input).map_err(|e| format!("Cannot read input: {e}"))?;
    if meta.len() == 0 || meta.len() > MAX_INPUT {
        return Err("Input is empty or exceeds the 4 GB input limit.".into());
    }
    let source = BlockCache::new(File::open(input).map_err(|e| format!("Cannot open input: {e}"))?)
        .map_err(|e| format!("Cannot prepare archive reader: {e}"))?;
    let format = detect(&source).ok_or_else(|| "This file type is not recognised by the extended extraction engine.".to_string())?;

    let mut limits = Limits::default();
    limits.max_extracted_bytes = 4 * 1024 * 1024 * 1024;
    limits.max_buffer_bytes = 128 * 1024 * 1024;
    limits.max_members = 50_000;
    limits.max_recursion = 8;
    let mut budget = Budget::new(limits);
    fs::create_dir_all(output).map_err(|e| format!("Cannot create output folder: {e}"))?;

    let mut seen = HashSet::new();
    let mut extracted = 0usize;
    let mut failure: Option<String> = None;

    let result = walk::<()>(format, &source, &mut budget, &mut |member, content, _budget| {
        if let Some(reason) = member.unsupported {
            failure = Some(format!("{} was recognised but could not be fully decoded: {reason}", member.name));
            return Some(());
        }

        let is_directory = member.name.ends_with('/')
            || member.mode.is_some_and(|mode| mode & 0o170000 == 0o040000);
        let trimmed_name = member.name.trim_end_matches('/');
        if trimmed_name.is_empty() {
            return None;
        }
        let relative = match safe_relative(trimmed_name, "extended archive") {
            Ok(path) => path,
            Err(error) => { failure = Some(error); return Some(()); }
        };
        if member.link.is_some()
            || member.mode.is_some_and(|mode| mode & 0o170000 == 0o120000)
        {
            failure = Some(format!("Symbolic links are not extracted: {}", member.name));
            return Some(());
        }
        if !seen.insert(relative.clone()) {
            failure = Some(format!("Duplicate extraction destination rejected: {}", relative.display()));
            return Some(());
        }
        let destination = output.join(&relative);

        if is_directory {
            if let Err(error) = fs::create_dir_all(&destination) {
                failure = Some(format!("Cannot create folder {}: {error}", relative.display()));
                return Some(());
            }
            return None;
        }

        let Some(content) = content else {
            // Some structured formats expose metadata without a file payload.
            return None;
        };
        if let Some(parent) = destination.parent() {
            if let Err(error) = fs::create_dir_all(parent) {
                failure = Some(format!("Cannot create folder: {error}"));
                return Some(());
            }
        }
        let mut file = match File::create(&destination) {
            Ok(file) => file,
            Err(error) => {
                failure = Some(format!("Cannot create {}: {error}", relative.display()));
                return Some(());
            }
        };
        let copied = match content {
            Member::Bytes(bytes) => {
                if let Err(error) = io::Write::write_all(&mut file, &bytes) {
                    failure = Some(format!("Cannot write {}: {error}", relative.display()));
                    return Some(());
                }
                bytes.len() as u64
            }
            Member::Stream(reader) => match io::copy(reader, &mut file) {
                Ok(size) => size,
                Err(error) => {
                    failure = Some(format!("Cannot extract {}: {error}", relative.display()));
                    return Some(());
                }
            },
        };
        let _ = copied;
        extracted += 1;
        None
    });

    if let Some(error) = failure {
        return Err(error);
    }
    result.map_err(|e| format!("Extended extraction stopped: {e}"))?;
    if extracted == 0 {
        return Err("The format was recognised, but no extractable file contents were found.".into());
    }
    Ok(())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tangiextract_extended_extract(
    input: *const c_char,
    output: *const c_char,
    error: *mut c_char,
    cap: usize,
) -> i32 {
    if input.is_null() || output.is_null() {
        write_error(error, cap, "Invalid input or output path.");
        return 1;
    }
    let input = unsafe { CStr::from_ptr(input) }.to_string_lossy();
    let output = unsafe { CStr::from_ptr(output) }.to_string_lossy();
    match extract_extended(Path::new(input.as_ref()), Path::new(output.as_ref())) {
        Ok(()) => 0,
        Err(message) => { write_error(error, cap, &message); 1 }
    }
}


/// C ABI entry point used by the Swift app for Inno Setup installers.
/// Return 0 on success, 1 when a valid Inno installer failed during extraction,
/// and 2 when the input could not be opened or parsed as Inno Setup.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tangiextract_inno_extract(
    input: *const c_char,
    output: *const c_char,
    progress: Option<extern "C" fn(u64, u64, *mut std::ffi::c_void)>,
    context: *mut std::ffi::c_void,
    error: *mut c_char,
    capacity: usize,
) -> i32 {
    if input.is_null() || output.is_null() {
        write_error(error, capacity, "Invalid input or output path.");
        return 2;
    }
    let input = unsafe { CStr::from_ptr(input) }.to_string_lossy().into_owned();
    let output = unsafe { CStr::from_ptr(output) }.to_string_lossy().into_owned();
    let file = match File::open(&input) {
        Ok(file) => file,
        Err(e) => {
            write_error(error, capacity, &format!("Cannot open installer: {e}"));
            return 2;
        }
    };
    let mut installer = match inno::Inno::new(BufReader::new(file)) {
        Ok(installer) => installer,
        Err(e) => {
            write_error(error, capacity, &format!("Not a supported Inno Setup installer: {e}"));
            return 2;
        }
    };
    match extract_inno_opened(&mut installer, Path::new(&input), Path::new(&output), progress, context) {
        Ok(()) => 0,
        Err(message) => {
            write_error(error, capacity, &message);
            1
        }
    }
}

#[cfg(test)]
mod inno_path_tests {
    use super::{inno_destination_relative, is_gog_galaxy_chunk_path};
    use std::path::Path;

    #[test]
    fn maps_windows_inno_roots_into_safe_folders() {
        assert_eq!(inno_destination_relative(r"{app}\Data Files\Morrowind.esm").unwrap(), Path::new("app/Data Files/Morrowind.esm"));
        assert_eq!(inno_destination_relative(r"{commonpf}\Game\game.exe").unwrap(), Path::new("commonpf/Game/game.exe"));
    }

    #[test]
    fn detects_gog_galaxy_chunk_layout() {
        assert!(is_gog_galaxy_chunk_path(Path::new("tmp/ab/d7/abd72c0dddc45f2ce6098ce3a286066a")));
        assert!(!is_gog_galaxy_chunk_path(Path::new("GameData/base/assets.pk3")));
        assert!(!is_gog_galaxy_chunk_path(Path::new("tmp/not-a-hash/file")));
    }

    #[test]
    fn rejects_unsafe_or_empty_destinations() {
        assert!(inno_destination_relative(r"C:\Windows\system32\x.dll").is_err());
        assert!(inno_destination_relative(r"{app}\..\outside.dll").is_err());
        assert!(inno_destination_relative("").is_err());
    }
}
