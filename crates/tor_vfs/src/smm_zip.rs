//! Clean-room ZIP reader and SWTOR Mod Manager (SMM) archive translator.
//!
//! Reads only the Central Directory at scan time (no extraction to disk, no
//! upfront decompression). Entry payloads are inflated on demand using
//! `miniz_oxide` when `read_hash` or `read_hash_prefix` is called.

use crate::myp::Error;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

const SIG_EOCD: u32 = 0x0605_4b50;
const SIG_ZIP64_LOCATOR: u32 = 0x0706_4b50;
const SIG_ZIP64_EOCD: u32 = 0x0606_4b50;
const SIG_CD: u32 = 0x0201_4b50;
const SIG_LFH: u32 = 0x0403_4b50;

pub const METHOD_STORED: u16 = 0;
pub const METHOD_DEFLATE: u16 = 8;

/// Metadata for a single file inside a `.zip` archive, from its Central Directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZipEntryMeta {
    pub zip_path: PathBuf,
    pub member: String,
    pub local_header_offset: u64,
    pub compressed_size: u64,
    pub uncompressed_size: u64,
    pub crc32: u32,
    pub method: u16,
}

/// A parsed `replace` mapping from `settings.txt` or a raw asset entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ZipAssetTarget {
    /// Exact game path (e.g. `/resources/art/dynamic/.../x.dds`), from `replace` or `resources/...`.
    GamePath(String),
    /// 16-hex-digit hash filename (e.g. `0123456789abcdef.dds`).
    Hash(u64),
    /// Flat basename to resolve via `Install::names`.
    Basename(String),
}

/// One asset override entry inside an SMM `.zip` package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZipAssetOverride {
    pub target: ZipAssetTarget,
    pub entry: ZipEntryMeta,
}

/// One `replacenode` entry from `settings.txt` (requires restart unless `npp.*`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZipNodeOverride {
    pub gom_fqn: String,
    pub member_path: String,
    pub entry: Option<ZipEntryMeta>,
}

/// Target of a `replacewem` directive in `settings.txt`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ZipWemTarget {
    ZipEntry(ZipEntryMeta),
    SwapWemId(u32),
}

/// One `replacewem` entry from `settings.txt`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZipWemOverride {
    pub wem_id: u32,
    pub target: ZipWemTarget,
}

/// Result of scanning a `.zip` file in `override/`.
#[derive(Debug, Clone)]
pub struct ScannedZip {
    pub id: String,
    pub name: String,
    pub description: String,
    pub has_settings: bool,
    pub assets: Vec<ZipAssetOverride>,
    pub node_overrides: Vec<ZipNodeOverride>,
    pub wem_overrides: Vec<ZipWemOverride>,
    /// All member extensions seen (lowercase, without leading dot), for classification.
    pub extensions: Vec<String>,
}

/// Derives a valid `tor_vfs` package id (`[a-z0-9._-]`, starting with `[a-z0-9]`)
/// from a `.zip` filename stem.
pub fn derive_zip_id(path: &Path) -> String {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("zip-addon");
    let mut out = String::with_capacity(stem.len());
    let mut prev_dash = false;
    for ch in stem.chars() {
        let c = ch.to_ascii_lowercase();
        if c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_') {
            out.push(c);
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with(['-', '.', '_']) {
        out.pop();
    }
    while out.starts_with(['.', '_', '-']) {
        out.remove(0);
    }
    if out.is_empty() {
        return "zip-addon".to_string();
    }
    if !out
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    {
        out.insert_str(0, "z-");
    }
    out
}

/// Normalizes a ZIP member path and rejects `..` traversal or absolute/drive paths.
fn normalize_member_path(raw: &str) -> Result<String, String> {
    let replaced = raw.replace('\\', "/");
    let trimmed = replaced.trim_start_matches("./").trim_start_matches('/');
    if trimmed.is_empty() {
        return Err("empty zip member path".to_string());
    }
    if trimmed.as_bytes().get(1) == Some(&b':') {
        return Err(format!("zip member `{raw}` has a drive prefix"));
    }
    let mut parts = Vec::new();
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err(format!("zip member `{raw}` contains `..` traversal"));
        }
        parts.push(seg);
    }
    if parts.is_empty() {
        return Err("empty zip member path".to_string());
    }
    Ok(parts.join("/"))
}

fn read_u16_le(buf: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([buf[off], buf[off + 1]])
}

fn read_u32_le(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

fn read_u64_le(buf: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        buf[off],
        buf[off + 1],
        buf[off + 2],
        buf[off + 3],
        buf[off + 4],
        buf[off + 5],
        buf[off + 6],
        buf[off + 7],
    ])
}

/// Reads only the Central Directory of `zip_path` and returns all file entries.
pub fn read_central_directory(zip_path: &Path) -> Result<Vec<ZipEntryMeta>, String> {
    let mut file = File::open(zip_path).map_err(|e| format!("{}: {e}", zip_path.display()))?;
    let file_len = file
        .metadata()
        .map_err(|e| format!("{}: {e}", zip_path.display()))?
        .len();
    if file_len < 22 {
        return Err("file too small to be a zip archive".to_string());
    }

    let search_len = file_len.min(65_535 + 22) as usize;
    let search_start = file_len - search_len as u64;
    file.seek(SeekFrom::Start(search_start))
        .map_err(|e| format!("seek EOCD: {e}"))?;
    let mut tail = vec![0u8; search_len];
    file.read_exact(&mut tail)
        .map_err(|e| format!("read EOCD: {e}"))?;

    let eocd_rel = (0..=tail.len() - 22)
        .rev()
        .find(|&i| {
            read_u32_le(&tail, i) == SIG_EOCD
                && i + 22 + usize::from(read_u16_le(&tail, i + 20)) == tail.len()
        })
        .ok_or_else(|| "missing End of Central Directory record".to_string())?;

    let mut total_entries = u64::from(read_u16_le(&tail, eocd_rel + 10));
    let mut cd_size = u64::from(read_u32_le(&tail, eocd_rel + 12));
    let mut cd_offset = u64::from(read_u32_le(&tail, eocd_rel + 16));

    // Check for ZIP64 End of Central Directory Locator right before EOCD.
    if (cd_offset == 0xFFFF_FFFF || cd_size == 0xFFFF_FFFF || total_entries == 0xFFFF)
        && eocd_rel >= 20
        && read_u32_le(&tail, eocd_rel - 20) == SIG_ZIP64_LOCATOR
    {
        let zip64_eocd_offset = read_u64_le(&tail, eocd_rel - 12);
        if zip64_eocd_offset + 56 <= file_len {
            file.seek(SeekFrom::Start(zip64_eocd_offset))
                .map_err(|e| format!("seek ZIP64 EOCD: {e}"))?;
            let mut z64 = [0u8; 56];
            file.read_exact(&mut z64)
                .map_err(|e| format!("read ZIP64 EOCD: {e}"))?;
            if read_u32_le(&z64, 0) == SIG_ZIP64_EOCD {
                total_entries = read_u64_le(&z64, 32);
                cd_size = read_u64_le(&z64, 40);
                cd_offset = read_u64_le(&z64, 48);
            }
        }
    }

    if cd_offset.saturating_add(cd_size) > file_len {
        return Err("central directory extends past end of file".to_string());
    }

    file.seek(SeekFrom::Start(cd_offset))
        .map_err(|e| format!("seek central directory: {e}"))?;
    let mut cd = vec![0u8; cd_size as usize];
    file.read_exact(&mut cd)
        .map_err(|e| format!("read central directory: {e}"))?;

    let mut entries = Vec::with_capacity((total_entries as usize).min(65_536));
    let mut pos = 0usize;
    while pos + 46 <= cd.len() {
        if read_u32_le(&cd, pos) != SIG_CD {
            return Err(format!(
                "invalid central directory signature at offset {pos}"
            ));
        }
        let flags = read_u16_le(&cd, pos + 8);
        let method = read_u16_le(&cd, pos + 10);
        let crc32 = read_u32_le(&cd, pos + 16);
        let mut comp_size = u64::from(read_u32_le(&cd, pos + 20));
        let mut uncomp_size = u64::from(read_u32_le(&cd, pos + 24));
        let name_len = usize::from(read_u16_le(&cd, pos + 28));
        let extra_len = usize::from(read_u16_le(&cd, pos + 30));
        let comment_len = usize::from(read_u16_le(&cd, pos + 32));
        let mut local_offset = u64::from(read_u32_le(&cd, pos + 42));

        let record_end = pos + 46 + name_len + extra_len + comment_len;
        if record_end > cd.len() {
            return Err("truncated central directory entry".to_string());
        }

        let raw_name = &cd[pos + 46..pos + 46 + name_len];
        let name_str = String::from_utf8_lossy(raw_name);

        // Parse ZIP64 extra field if any sentinel is present.
        if comp_size == 0xFFFF_FFFF || uncomp_size == 0xFFFF_FFFF || local_offset == 0xFFFF_FFFF {
            let extra = &cd[pos + 46 + name_len..pos + 46 + name_len + extra_len];
            let mut ep = 0usize;
            while ep + 4 <= extra.len() {
                let id = read_u16_le(extra, ep);
                let sz = usize::from(read_u16_le(extra, ep + 2));
                ep += 4;
                if ep + sz > extra.len() {
                    break;
                }
                if id == 0x0001 {
                    let mut fp = ep;
                    if uncomp_size == 0xFFFF_FFFF && fp + 8 <= ep + sz {
                        uncomp_size = read_u64_le(extra, fp);
                        fp += 8;
                    }
                    if comp_size == 0xFFFF_FFFF && fp + 8 <= ep + sz {
                        comp_size = read_u64_le(extra, fp);
                        fp += 8;
                    }
                    if local_offset == 0xFFFF_FFFF && fp + 8 <= ep + sz {
                        local_offset = read_u64_le(extra, fp);
                    }
                    break;
                }
                ep += sz;
            }
        }

        pos = record_end;

        // Skip directory entries.
        if name_str.ends_with('/') || name_str.ends_with('\\') {
            continue;
        }
        if flags & 0x0001 != 0 {
            return Err(format!("encrypted zip entry `{name_str}` is not supported"));
        }
        if method != METHOD_STORED && method != METHOD_DEFLATE {
            return Err(format!(
                "unsupported zip compression method {method} for `{name_str}`"
            ));
        }

        let member = normalize_member_path(&name_str)?;
        entries.push(ZipEntryMeta {
            zip_path: zip_path.to_path_buf(),
            member,
            local_header_offset: local_offset,
            compressed_size: comp_size,
            uncompressed_size: uncomp_size,
            crc32,
            method,
        });
    }

    Ok(entries)
}

/// Reads and (if deflated) decompresses a full entry from its `.zip` file.
pub fn read_entry(entry: &ZipEntryMeta) -> Result<Vec<u8>, Error> {
    let mut file = File::open(&entry.zip_path)
        .map_err(|e| Error::Io(format!("{}: {e}", entry.zip_path.display())))?;
    file.seek(SeekFrom::Start(entry.local_header_offset))
        .map_err(|e| Error::Io(format!("{}: seek LFH: {e}", entry.zip_path.display())))?;
    let mut lfh = [0u8; 30];
    file.read_exact(&mut lfh)
        .map_err(|e| Error::Io(format!("{}: read LFH: {e}", entry.zip_path.display())))?;
    if read_u32_le(&lfh, 0) != SIG_LFH {
        return Err(Error::Io(format!(
            "{}: invalid local file header for `{}`",
            entry.zip_path.display(),
            entry.member
        )));
    }
    let name_len = u64::from(read_u16_le(&lfh, 26));
    let extra_len = u64::from(read_u16_le(&lfh, 28));
    let data_offset = entry.local_header_offset + 30 + name_len + extra_len;
    file.seek(SeekFrom::Start(data_offset))
        .map_err(|e| Error::Io(format!("{}: seek data: {e}", entry.zip_path.display())))?;

    if entry.method == METHOD_STORED {
        let mut buf = vec![0u8; entry.uncompressed_size as usize];
        file.read_exact(&mut buf)
            .map_err(|e| Error::Io(format!("{}: read stored: {e}", entry.zip_path.display())))?;
        return Ok(buf);
    }

    if entry.method == METHOD_DEFLATE {
        let mut comp = vec![0u8; entry.compressed_size as usize];
        file.read_exact(&mut comp)
            .map_err(|e| Error::Io(format!("{}: read deflate: {e}", entry.zip_path.display())))?;
        return miniz_oxide::inflate::decompress_to_vec(&comp).map_err(|e| {
            Error::Io(format!(
                "{}: deflate `{}`: {e:?}",
                entry.zip_path.display(),
                entry.member
            ))
        });
    }

    Err(Error::Io(format!(
        "{}: unsupported compression method {} for `{}`",
        entry.zip_path.display(),
        entry.method,
        entry.member
    )))
}

/// Reads at most `n` uncompressed bytes of a zip entry.
/// Stored entries read only `n` bytes; deflated entries inflate and truncate.
pub fn read_entry_prefix(entry: &ZipEntryMeta, n: usize) -> Result<Vec<u8>, Error> {
    if entry.method == METHOD_STORED {
        let mut file = File::open(&entry.zip_path)
            .map_err(|e| Error::Io(format!("{}: {e}", entry.zip_path.display())))?;
        file.seek(SeekFrom::Start(entry.local_header_offset))
            .map_err(|e| Error::Io(format!("{}: seek LFH: {e}", entry.zip_path.display())))?;
        let mut lfh = [0u8; 30];
        file.read_exact(&mut lfh)
            .map_err(|e| Error::Io(format!("{}: read LFH: {e}", entry.zip_path.display())))?;
        if read_u32_le(&lfh, 0) != SIG_LFH {
            return Err(Error::Io(format!(
                "{}: invalid local file header for `{}`",
                entry.zip_path.display(),
                entry.member
            )));
        }
        let name_len = u64::from(read_u16_le(&lfh, 26));
        let extra_len = u64::from(read_u16_le(&lfh, 28));
        file.seek(SeekFrom::Start(
            entry.local_header_offset + 30 + name_len + extra_len,
        ))
        .map_err(|e| Error::Io(format!("{}: seek data: {e}", entry.zip_path.display())))?;
        let take = n.min(entry.uncompressed_size as usize);
        let mut buf = vec![0u8; take];
        file.read_exact(&mut buf)
            .map_err(|e| Error::Io(format!("{}: read prefix: {e}", entry.zip_path.display())))?;
        return Ok(buf);
    }

    let mut full = read_entry(entry)?;
    full.truncate(n);
    Ok(full)
}

/// Finds `settings.txt` (case-insensitive) at zip root or inside a single
/// top-level wrapper directory. Returns `(entry, Option<wrapper_prefix>)`.
fn find_settings(entries: &[ZipEntryMeta]) -> Option<(&ZipEntryMeta, Option<String>)> {
    if let Some(e) = entries
        .iter()
        .find(|e| e.member.eq_ignore_ascii_case("settings.txt"))
    {
        return Some((e, None));
    }
    let first_seg = entries.first()?.member.split('/').next()?;
    let all_under_wrapper = entries.iter().all(|e| {
        e.member.starts_with(first_seg) && e.member.as_bytes().get(first_seg.len()) == Some(&b'/')
    });
    if !all_under_wrapper {
        return None;
    }
    let target = format!("{first_seg}/settings.txt");
    entries
        .iter()
        .find(|e| e.member.eq_ignore_ascii_case(&target))
        .map(|e| (e, Some(format!("{first_seg}/"))))
}

fn is_divider_comment(comment_body: &str) -> bool {
    let trimmed = comment_body.trim();
    if trimmed.is_empty() {
        return true;
    }
    if trimmed.starts_with("---") || trimmed.starts_with("===") {
        return true;
    }
    trimmed
        .chars()
        .all(|c| matches!(c, '-' | '=' | '*' | '_' | '~' | ' '))
}

/// Splits a command line into arguments, supporting `"quoted"` tokens.
fn split_args(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    for c in line.chars() {
        match c {
            '"' => {
                in_quotes = !in_quotes;
            }
            c if c.is_whitespace() && !in_quotes => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn ext_lower(path: &str) -> Option<String> {
    let file = path.rsplit('/').next().unwrap_or(path);
    let (_, ext) = file.rsplit_once('.')?;
    Some(ext.to_ascii_lowercase())
}

fn hash_stem(path: &str) -> Option<u64> {
    let file = path.rsplit('/').next().unwrap_or(path);
    let stem = file.rsplit_once('.').map_or(file, |(s, _)| s);
    (stem.len() == 16)
        .then(|| u64::from_str_radix(stem, 16).ok())
        .flatten()
}

/// Parses a 64-bit MYP hash in `PH_SH` (`5F423E71_A8ECAF73`), `0x...` hex,
/// 16-char hex, or decimal `u64` format.
pub fn parse_myp_hash(raw: &str) -> Option<u64> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Some((ph_str, sh_str)) = s.split_once('_') {
        if ph_str.is_empty()
            || sh_str.is_empty()
            || ph_str.len() > 8
            || sh_str.len() > 8
            || !ph_str.bytes().all(|b| b.is_ascii_hexdigit())
            || !sh_str.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return None;
        }
        let ph = u32::from_str_radix(ph_str, 16).ok()?;
        let sh = u32::from_str_radix(sh_str, 16).ok()?;
        // SMM's PH_SH is primary (c, low 32 bits at MYP +20) followed by
        // secondary (b, high 32 bits at MYP +24), matching ((b << 32) | c).
        return Some((u64::from(sh) << 32) | u64::from(ph));
    }
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        if hex.is_empty() || hex.len() > 16 {
            return None;
        }
        return u64::from_str_radix(hex, 16).ok();
    }
    if s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return u64::from_str_radix(s, 16).ok();
    }
    if s.bytes().all(|b| b.is_ascii_digit()) {
        return s.parse::<u64>().ok();
    }
    None
}

/// Scans a `.zip` archive in `override/` and translates all 3 SMM variants.
pub fn scan_zip(zip_path: &Path) -> Result<ScannedZip, String> {
    let entries = read_central_directory(zip_path)?;
    let id = derive_zip_id(zip_path);
    let default_name = zip_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(&id)
        .to_string();

    if let Some((settings_entry, wrapper_prefix)) = find_settings(&entries) {
        let bytes = read_entry(settings_entry).map_err(|e| e.to_string())?;
        let raw_text = String::from_utf8_lossy(&bytes);
        let text = raw_text.strip_prefix('\u{feff}').unwrap_or(&raw_text);

        let mut name = default_name;
        let mut description = String::new();
        let mut found_header = false;
        let mut assets = Vec::new();
        let mut node_overrides = Vec::new();
        let mut wem_overrides = Vec::new();
        let mut extensions = Vec::new();
        let mut seen_assets: HashSet<u64> = HashSet::new();
        let mut seen_nodes: HashSet<String> = HashSet::new();
        let mut seen_wems: HashSet<u32> = HashSet::new();

        // Build case-insensitive lookup maps for member resolution.
        let mut by_exact: HashMap<String, &ZipEntryMeta> = HashMap::with_capacity(entries.len());
        let mut by_lower: HashMap<String, &ZipEntryMeta> = HashMap::with_capacity(entries.len());
        for e in &entries {
            by_exact.insert(e.member.clone(), e);
            by_lower.insert(e.member.to_ascii_lowercase(), e);
        }

        let resolve_member = |raw_member: &str| -> Result<Option<&ZipEntryMeta>, String> {
            let norm = normalize_member_path(raw_member)?;
            if let Some(prefix) = &wrapper_prefix {
                let with_prefix = format!("{prefix}{norm}");
                if let Some(e) = by_exact.get(&with_prefix) {
                    return Ok(Some(*e));
                }
                if let Some(e) = by_lower.get(&with_prefix.to_ascii_lowercase()) {
                    return Ok(Some(*e));
                }
            }
            if let Some(e) = by_exact.get(&norm) {
                return Ok(Some(*e));
            }
            Ok(by_lower.get(&norm.to_ascii_lowercase()).copied())
        };

        for raw_line in text.lines() {
            let trimmed = raw_line.trim();
            if trimmed.is_empty() || trimmed.starts_with(';') {
                continue;
            }
            if let Some(comment) = trimmed.strip_prefix('#') {
                if !found_header && !is_divider_comment(comment) {
                    let clean = comment.trim();
                    if let Some((n, d)) = clean.split_once(':') {
                        let n = n.trim();
                        if !n.is_empty() {
                            name = n.to_string();
                            description = d.trim().to_string();
                        }
                    } else {
                        name = clean.to_string();
                    }
                    found_header = true;
                }
                continue;
            }

            let args = split_args(trimmed);
            if args.is_empty() {
                continue;
            }
            if args[0].eq_ignore_ascii_case("replace") && args.len() >= 3 {
                let mut game_path = args[1].replace('\\', "/");
                if !game_path.starts_with('/') {
                    game_path.insert(0, '/');
                }
                let member_raw = args[2..].join(" ");
                let Some(entry) = resolve_member(&member_raw)? else {
                    continue;
                };
                let target_hash = crate::hash::file_hash(&game_path);
                if !seen_assets.insert(target_hash) {
                    continue;
                }
                if let Some(ext) = ext_lower(&game_path).or_else(|| ext_lower(&entry.member)) {
                    extensions.push(ext);
                }
                assets.push(ZipAssetOverride {
                    target: ZipAssetTarget::GamePath(game_path),
                    entry: entry.clone(),
                });
            } else if args[0].eq_ignore_ascii_case("replacehash") && args.len() >= 3 {
                let Some(target_hash) = parse_myp_hash(&args[1]) else {
                    continue;
                };
                let member_raw = args[2..].join(" ");
                let Some(entry) = resolve_member(&member_raw)? else {
                    continue;
                };
                if !seen_assets.insert(target_hash) {
                    continue;
                }
                if let Some(ext) = ext_lower(&entry.member) {
                    extensions.push(ext);
                }
                assets.push(ZipAssetOverride {
                    target: ZipAssetTarget::Hash(target_hash),
                    entry: entry.clone(),
                });
            } else if args[0].eq_ignore_ascii_case("replacenode") && args.len() >= 3 {
                let fqn_lower = args[1].trim().to_ascii_lowercase();
                let gom_fqn = fqn_lower
                    .strip_suffix(".node")
                    .unwrap_or(&fqn_lower)
                    .to_string();
                let member_raw = args[2..].join(" ");
                let Some(entry) = resolve_member(&member_raw)? else {
                    continue;
                };
                if !seen_nodes.insert(gom_fqn.clone()) {
                    continue;
                }
                extensions.push("node".to_string());
                node_overrides.push(ZipNodeOverride {
                    gom_fqn,
                    member_path: member_raw,
                    entry: Some(entry.clone()),
                });
            } else if args[0].eq_ignore_ascii_case("replacewem") && args.len() >= 3 {
                let Ok(wem_id) = args[1].trim().parse::<u32>() else {
                    continue;
                };
                let target = if args.len() == 3
                    && let Ok(other_id) = args[2].trim().parse::<u32>()
                {
                    ZipWemTarget::SwapWemId(other_id)
                } else {
                    let member_raw = args[2..].join(" ");
                    let Some(entry) = resolve_member(&member_raw)? else {
                        continue;
                    };
                    ZipWemTarget::ZipEntry(entry.clone())
                };
                if !seen_wems.insert(wem_id) {
                    continue;
                }
                extensions.push("wem".to_string());
                wem_overrides.push(ZipWemOverride { wem_id, target });
            }
        }

        return Ok(ScannedZip {
            id,
            name,
            description,
            has_settings: true,
            assets,
            node_overrides,
            wem_overrides,
            extensions,
        });
    }

    // Variant 3: No settings.txt — raw asset zip.
    let mut assets = Vec::new();
    let mut extensions = Vec::new();
    for entry in entries {
        if let Some(ext) = ext_lower(&entry.member) {
            extensions.push(ext);
        }
        let lower_member = entry.member.to_ascii_lowercase();
        let target = if let Some(h) = hash_stem(&entry.member) {
            ZipAssetTarget::Hash(h)
        } else if lower_member.starts_with("resources/") && entry.member.len() > "resources/".len()
        {
            ZipAssetTarget::GamePath(format!("/{}", entry.member))
        } else if let Some(idx) = lower_member.find("/resources/")
            && entry.member.len() > idx + "/resources/".len()
        {
            ZipAssetTarget::GamePath(entry.member[idx..].to_string())
        } else {
            let base = entry
                .member
                .rsplit('/')
                .next()
                .unwrap_or(&entry.member)
                .to_ascii_lowercase();
            ZipAssetTarget::Basename(base)
        };
        assets.push(ZipAssetOverride { target, entry });
    }

    Ok(ScannedZip {
        id,
        name: default_name,
        description: String::new(),
        has_settings: false,
        assets,
        node_overrides: vec![],
        wem_overrides: vec![],
        extensions,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn build_stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut cd = Vec::new();
        for &(name, data) in entries {
            let local_off = out.len() as u32;
            let name_bytes = name.as_bytes();
            let size = data.len() as u32;
            // Local file header (30 bytes + name)
            out.extend_from_slice(&SIG_LFH.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes()); // version needed
            out.extend_from_slice(&0u16.to_le_bytes()); // flags
            out.extend_from_slice(&METHOD_STORED.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes()); // time
            out.extend_from_slice(&0u16.to_le_bytes()); // date
            out.extend_from_slice(&0u32.to_le_bytes()); // crc32
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes()); // extra len
            out.extend_from_slice(name_bytes);
            out.extend_from_slice(data);

            // Central directory header (46 bytes + name)
            cd.extend_from_slice(&SIG_CD.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes()); // version made by
            cd.extend_from_slice(&20u16.to_le_bytes()); // version needed
            cd.extend_from_slice(&0u16.to_le_bytes()); // flags
            cd.extend_from_slice(&METHOD_STORED.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes()); // time
            cd.extend_from_slice(&0u16.to_le_bytes()); // date
            cd.extend_from_slice(&0u32.to_le_bytes()); // crc32
            cd.extend_from_slice(&size.to_le_bytes());
            cd.extend_from_slice(&size.to_le_bytes());
            cd.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes()); // extra len
            cd.extend_from_slice(&0u16.to_le_bytes()); // comment len
            cd.extend_from_slice(&0u16.to_le_bytes()); // disk start
            cd.extend_from_slice(&0u16.to_le_bytes()); // int attrs
            cd.extend_from_slice(&0u32.to_le_bytes()); // ext attrs
            cd.extend_from_slice(&local_off.to_le_bytes());
            cd.extend_from_slice(name_bytes);
        }
        let cd_off = out.len() as u32;
        let cd_size = cd.len() as u32;
        let count = entries.len() as u16;
        out.extend_from_slice(&cd);

        // End of central directory (22 bytes)
        out.extend_from_slice(&SIG_EOCD.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // disk
        out.extend_from_slice(&0u16.to_le_bytes()); // cd disk
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_off.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // comment len
        out
    }

    #[test]
    fn variant3_wrapped_resources_path_resolves_to_game_path() {
        let zip_bytes =
            build_stored_zip(&[("WrapperDir/Resources/Art/Dynamic/Test/foo.dds", b"DDS test")]);
        let path = std::env::temp_dir().join("tor_vfs_variant3_wrapped_resources_test.zip");
        {
            let mut f = std::fs::File::create(&path).expect("create temp zip");
            f.write_all(&zip_bytes).expect("write temp zip");
        }
        let scanned = scan_zip(&path).expect("scan_zip");
        let _ = std::fs::remove_file(&path);
        assert!(!scanned.has_settings);
        assert_eq!(scanned.assets.len(), 1);
        assert_eq!(
            scanned.assets[0].target,
            ZipAssetTarget::GamePath("/Resources/Art/Dynamic/Test/foo.dds".to_string())
        );
    }

    #[test]
    fn parse_myp_hash_supports_ph_sh_hex_and_decimal() {
        assert_eq!(
            parse_myp_hash("88289B86_F883F02B"),
            Some(crate::hash::file_hash("/resources/systemgenerated/buckets/0.bkt"))
        );
        assert_eq!(parse_myp_hash("5F423E71_A8ECAF73"), Some(0xA8EC_AF73_5F42_3E71));
        assert_eq!(parse_myp_hash("0x5f423e71a8ecaf73"), Some(0x5F42_3E71_A8EC_AF73));
        assert_eq!(parse_myp_hash("5f423e71a8ecaf73"), Some(0x5F42_3E71_A8EC_AF73));
        assert_eq!(parse_myp_hash("6864117439952367475"), Some(0x5F42_3E71_A8EC_AF73));
        assert_eq!(parse_myp_hash("not_a_hash"), None);
        assert_eq!(parse_myp_hash(""), None);
    }

    #[test]
    fn settings_supports_all_directives_comments_and_first_enabled_wins() {
        let settings = "\u{feff}\
#-----AUDIO & ASSETS-----\r\n\
;replace \\resources\\art\\a.dds files/disabled.dds\r\n\
#My Mod : Does things.\r\n\
replace \\resources\\art\\a.dds files\\first.dds\r\n\
replace /resources/art/a.dds files/second.dds\r\n\
replacehash 5F423E71_A8ECAF73 files/hashed.dds\r\n\
;replacenode npp.disabled nodes/disabled.node\r\n\
replacenode NPP.Test.Npc.node nodes/first.node\r\n\
replacenode npp.test.npc nodes/second.node\r\n\
replacewem 111222333 audio/custom.wem\r\n\
replacewem 111222333 audio/ignored.wem\r\n\
replacewem 444555666 777888999\r\n";
        let zip_bytes = build_stored_zip(&[
            ("SETTINGS.txt", settings.as_bytes()),
            ("files/disabled.dds", b"disabled"),
            ("files/first.dds", b"first"),
            ("files/second.dds", b"second"),
            ("files/hashed.dds", b"hashed"),
            ("nodes/disabled.node", b"ndis"),
            ("nodes/first.node", b"nfirst"),
            ("nodes/second.node", b"nsecond"),
            ("audio/custom.wem", b"RIFF"),
            ("audio/ignored.wem", b"NOPE"),
        ]);
        let path = std::env::temp_dir().join("tor_vfs_all_directives_test.zip");
        std::fs::write(&path, zip_bytes).expect("write temp zip");
        let scanned = scan_zip(&path).expect("scan_zip");
        let _ = std::fs::remove_file(&path);

        assert!(scanned.has_settings);
        assert_eq!(scanned.name, "My Mod");
        assert_eq!(scanned.description, "Does things.");
        assert_eq!(scanned.assets.len(), 2);
        assert_eq!(
            scanned.assets[0].target,
            ZipAssetTarget::GamePath("/resources/art/a.dds".to_string())
        );
        assert_eq!(scanned.assets[0].entry.member, "files/first.dds");
        assert_eq!(
            scanned.assets[1].target,
            ZipAssetTarget::Hash(0xA8EC_AF73_5F42_3E71)
        );
        assert_eq!(scanned.node_overrides.len(), 1);
        assert_eq!(scanned.node_overrides[0].gom_fqn, "npp.test.npc");
        assert_eq!(
            scanned.node_overrides[0].entry.as_ref().unwrap().member,
            "nodes/first.node"
        );
        assert_eq!(scanned.wem_overrides.len(), 2);
        assert_eq!(scanned.wem_overrides[0].wem_id, 111222333);
        assert!(matches!(
            &scanned.wem_overrides[0].target,
            ZipWemTarget::ZipEntry(e) if e.member == "audio/custom.wem"
        ));
        assert_eq!(
            scanned.wem_overrides[1],
            ZipWemOverride {
                wem_id: 444555666,
                target: ZipWemTarget::SwapWemId(777888999),
            }
        );
    }
}
