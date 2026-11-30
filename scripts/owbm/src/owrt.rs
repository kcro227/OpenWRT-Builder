use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwrtTarget {
    pub board: String,
    pub subtarget: Option<String>,
}

impl OwrtTarget {
    pub fn id(&self) -> String {
        match &self.subtarget {
            Some(s) => format!("{}/{}", self.board, s),
            None => self.board.clone(),
        }
    }

    pub fn dir_name(&self) -> String {
        match &self.subtarget {
            Some(s) => format!("{}_{}", self.board, s),
            None => self.board.clone(),
        }
    }

    pub fn bin_rel_path(&self) -> String {
        self.id()
    }

    pub fn parse(s: &str) -> Result<Self> {
        let parts: Vec<&str> = s.split('/').collect();
        match parts.as_slice() {
            [b] if !b.is_empty() => Ok(Self { board: b.to_string(), subtarget: None }),
            [b, s2] if !b.is_empty() && !s2.is_empty() => Ok(Self {
                board: b.to_string(),
                subtarget: Some(s2.to_string()),
            }),
            _ => bail!("无效的 OpenWrt target 写法：{}（应为 board 或 board/subtarget）", s),
        }
    }

    pub fn resolve(input: &str, known: &[OwrtTarget]) -> Result<Self> {
        if let Some(t) = known.iter().find(|t| t.id() == input || t.dir_name() == input) {
            return Ok(t.clone());
        }
        let parsed = Self::parse(input)?;
        if known.iter().any(|t| t == &parsed) {
            return Ok(parsed);
        }
        let avail: Vec<String> = known.iter().map(|t| t.id()).collect();
        bail!(
            "未知的 OpenWrt target：{}（可选：{}）",
            input,
            if avail.is_empty() { "无".to_string() } else { avail.join(", ") }
        )
    }
}

fn make_var(line: &str, key: &str) -> Option<String> {
    let rest = line.strip_prefix(key)?;
    let rest = rest.trim_start();
    let rest = rest.strip_prefix(":=").or_else(|| rest.strip_prefix("="))?;
    Some(rest.trim().to_string())
}

pub fn parse_board_makefile(content: &str) -> (Option<String>, Vec<String>) {
    let mut board = None;
    let mut subs: Vec<String> = Vec::new();
    for raw in content.lines() {
        let line = raw.trim();
        if board.is_none() {
            if let Some(v) = make_var(line, "BOARD") {
                if !v.is_empty() {
                    board = Some(v);
                }
            }
        }
        if let Some(v) = make_var(line, "SUBTARGETS") {
            subs = v.split_whitespace().map(|x| x.to_string()).collect();
        }
    }
    (board, subs)
}

pub fn scan_owrt_targets(src_dir: &Path) -> Result<Vec<OwrtTarget>> {
    let linux_dir = src_dir.join("target").join("linux");
    if !linux_dir.is_dir() {
        bail!("{} 不是 OpenWrt 源码树（缺 target/linux）", src_dir.display());
    }

    let mut dirs: Vec<PathBuf> = std::fs::read_dir(&linux_dir)
        .with_context(|| format!("读取 {} 失败", linux_dir.display()))?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();

    let mut out = Vec::new();
    for dir in dirs {
        let mk = dir.join("Makefile");
        if !mk.is_file() {
            continue;
        }
        let content = std::fs::read_to_string(&mk)
            .with_context(|| format!("读取 {} 失败", mk.display()))?;
        let (board, subs) = parse_board_makefile(&content);
        let Some(board) = board else {
            eprintln!("警告: {} 解析不出 BOARD，跳过", mk.display());
            continue;
        };
        if subs.is_empty() {
            let mut derived: Vec<String> = Vec::new();
            if let Ok(entries) = std::fs::read_dir(&dir) {
                for e in entries.flatten() {
                    let p = e.path();
                    if p.is_dir() && p.join("target.mk").is_file() {
                        if let Some(n) = p.file_name().and_then(|x| x.to_str()) {
                            derived.push(n.to_string());
                        }
                    }
                }
            }
            derived.sort();
            if derived.is_empty() {
                out.push(OwrtTarget { board, subtarget: None });
            } else {
                for s in derived {
                    out.push(OwrtTarget { board: board.clone(), subtarget: Some(s) });
                }
            }
        } else {
            for s in subs {
                out.push(OwrtTarget { board: board.clone(), subtarget: Some(s) });
            }
        }
    }

    out.sort_by(|a, b| a.id().cmp(&b.id()));
    Ok(out)
}

pub fn detect_from_config(config_path: &Path, known: &[OwrtTarget]) -> Result<Option<OwrtTarget>> {
    if !config_path.is_file() {
        return Ok(None);
    }
    let content = std::fs::read_to_string(config_path)
        .with_context(|| format!("读取 {} 失败", config_path.display()))?;

    let mut hits: Vec<OwrtTarget> = Vec::new();
    for t in known {
        let needle = format!("CONFIG_TARGET_{}=y", t.dir_name());
        if content.lines().any(|l| l.trim() == needle) {
            hits.push(t.clone());
        }
    }

    if hits.len() > 1 {
        bail!(
            "{} 里同时匹配到多个 target：{}，请用 owbm target use 明确指定",
            config_path.display(),
            hits.iter().map(|t| t.id()).collect::<Vec<_>>().join(", ")
        );
    }
    Ok(hits.into_iter().next())
}

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

pub fn sha256_hex(data: &[u8]) -> String {
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
        0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.chunks(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4], chunk[i * 4 + 1], chunk[i * 4 + 2], chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let mut a = h[0];
        let mut b = h[1];
        let mut c = h[2];
        let mut d = h[3];
        let mut e = h[4];
        let mut f = h[5];
        let mut g = h[6];
        let mut hh = h[7];

        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA256_K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    h.iter().map(|x| format!("{:08x}", x)).collect()
}

pub fn sha256_file(path: &Path) -> Result<Option<String>> {
    if !path.is_file() {
        return Ok(None);
    }
    let data = std::fs::read(path).with_context(|| format!("读取 {} 失败", path.display()))?;
    Ok(Some(sha256_hex(&data)))
}

pub fn archive_dir(targets_dir: &Path, owbm: &str, t: &OwrtTarget) -> PathBuf {
    targets_dir.join(owbm).join(t.dir_name())
}

pub fn archive_config(targets_dir: &Path, owbm: &str, t: &OwrtTarget) -> PathBuf {
    archive_dir(targets_dir, owbm, t).join(".config")
}

pub fn archive_packagelist(targets_dir: &Path, owbm: &str, t: &OwrtTarget) -> PathBuf {
    archive_dir(targets_dir, owbm, t).join("packagelist.txt")
}

pub fn is_dirty(src_config: &Path, archive_config: &Path) -> Result<bool> {
    let src = sha256_file(src_config)?;
    let arc = sha256_file(archive_config)?;
    match (src, arc) {
        (Some(a), Some(b)) => Ok(a != b),
        _ => Ok(true),
    }
}

pub fn parse_target_keys(content: &str) -> Vec<OwrtTarget> {
    let mut names: Vec<String> = Vec::new();
    for line in content.lines() {
        let l = line.trim();
        let Some(rest) = l.strip_prefix("CONFIG_TARGET_") else {
            continue;
        };
        let Some(name) = rest.strip_suffix("=y") else {
            continue;
        };
        if name.is_empty() {
            continue;
        }
        if !name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        {
            continue;
        }
        if !names.iter().any(|n| n == name) {
            names.push(name.to_string());
        }
    }

    let mut subs: Vec<OwrtTarget> = Vec::new();
    for n in &names {
        for (i, _) in n.match_indices('_') {
            let (b, s) = (&n[..i], &n[i + 1..]);
            if s.is_empty() {
                continue;
            }
            if names.iter().any(|x| x == b) {
                let t = OwrtTarget {
                    board: b.to_string(),
                    subtarget: Some(s.to_string()),
                };
                if !subs.iter().any(|x| x == &t) {
                    subs.push(t);
                }
            }
        }
    }
    if !subs.is_empty() {
        return subs;
    }
    names
        .into_iter()
        .map(|n| OwrtTarget {
            board: n,
            subtarget: None,
        })
        .collect()
}

pub fn detect_from_config_anywhere(config_path: &Path) -> Result<Option<OwrtTarget>> {
    if !config_path.is_file() {
        return Ok(None);
    }
    let content = std::fs::read_to_string(config_path)
        .with_context(|| format!("读取 {} 失败", config_path.display()))?;
    let mut cands = parse_target_keys(&content);
    if cands.len() > 1 {
        bail!(
            "{} 里同时出现多个 target：{}，请手工确认",
            config_path.display(),
            cands.iter().map(|t| t.id()).collect::<Vec<_>>().join(", ")
        );
    }
    Ok(cands.pop())
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub fn fmt_utc(secs: u64) -> String {
    let days = (secs / 86400) as i64;
    let rem = secs % 86400;
    let (y, m, d) = civil_from_days(days);
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        y,
        m,
        d,
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}
#[cfg(test)]
pub fn temp_dir_for_test(tag: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("owbm-test-{}-{}", std::process::id(), tag));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_id_with_subtarget() {
        let t = OwrtTarget { board: "mediatek".into(), subtarget: Some("filogic".into()) };
        assert_eq!(t.id(), "mediatek/filogic");
        assert_eq!(t.dir_name(), "mediatek_filogic");
        assert_eq!(t.bin_rel_path(), "mediatek/filogic");
    }

    #[test]
    fn test_dir_name_without_subtarget() {
        let t = OwrtTarget { board: "armsr".into(), subtarget: None };
        assert_eq!(t.id(), "armsr");
        assert_eq!(t.dir_name(), "armsr");
        assert_eq!(t.bin_rel_path(), "armsr");
    }

    #[test]
    fn test_parse_both_forms() {
        assert_eq!(OwrtTarget::parse("mediatek/filogic").unwrap().dir_name(), "mediatek_filogic");
        assert_eq!(OwrtTarget::parse("armsr").unwrap().id(), "armsr");
    }

    #[test]
    fn test_resolve_accepts_dir_name() {
        let known = vec![
            OwrtTarget { board: "mediatek".into(), subtarget: Some("filogic".into()) },
            OwrtTarget { board: "armsr".into(), subtarget: None },
        ];
        assert_eq!(OwrtTarget::resolve("mediatek_filogic", &known).unwrap().id(), "mediatek/filogic");
        assert_eq!(OwrtTarget::resolve("mediatek/filogic", &known).unwrap().id(), "mediatek/filogic");
        assert!(OwrtTarget::resolve("rockchip/armv8", &known).is_err());
    }
#[test]
fn test_parse_board_makefile_with_subtargets() {
    let content = "BOARD:=mediatek\nSUBTARGETS:=filogic mt7622\ninclude ../generic/target.mk\n";
    let (board, subs) = parse_board_makefile(content);
    assert_eq!(board.as_deref(), Some("mediatek"));
    assert_eq!(subs, vec!["filogic".to_string(), "mt7622".to_string()]);
}

#[test]
fn test_parse_board_makefile_without_subtargets() {
    let content = "BOARD = armsr\n";
    let (board, subs) = parse_board_makefile(content);
    assert_eq!(board.as_deref(), Some("armsr"));
    assert!(subs.is_empty());
}

#[test]
fn test_scan_board_without_subtarget() {
    let dir = temp_dir_for_test("scan-no-sub");
    let src = dir.join("src");
    std::fs::create_dir_all(src.join("target/linux/armsr")).unwrap();
    std::fs::write(src.join("target/linux/armsr/Makefile"), "BOARD:=armsr\n").unwrap();
    let got = scan_owrt_targets(&src).unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].id(), "armsr");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_scan_skips_dir_without_makefile_and_sorts() {
    let dir = temp_dir_for_test("scan-sort");
    let src = dir.join("src");
    std::fs::create_dir_all(src.join("target/linux/mediatek")).unwrap();
    std::fs::create_dir_all(src.join("target/linux/empty")).unwrap();
    std::fs::write(src.join("target/linux/mediatek/Makefile"), "BOARD:=mediatek\nSUBTARGETS:=filogic\n").unwrap();
    let got = scan_owrt_targets(&src).unwrap();
    assert_eq!(got.iter().map(|t| t.id()).collect::<Vec<_>>(), vec!["mediatek/filogic"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_detect_with_subtarget() {
    let dir = temp_dir_for_test("detect-sub");
    let cfg = dir.join(".config");
    std::fs::write(&cfg, "CONFIG_TARGET_mediatek=y\nCONFIG_TARGET_mediatek_filogic=y\n").unwrap();
    let known = vec![
        OwrtTarget { board: "mediatek".into(), subtarget: Some("filogic".into()) },
        OwrtTarget { board: "rockchip".into(), subtarget: Some("armv8".into()) },
    ];
    assert_eq!(detect_from_config(&cfg, &known).unwrap().unwrap().id(), "mediatek/filogic");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_detect_without_subtarget() {
    let dir = temp_dir_for_test("detect-nosub");
    let cfg = dir.join(".config");
    std::fs::write(&cfg, "CONFIG_TARGET_armsr=y\n").unwrap();
    let known = vec![OwrtTarget { board: "armsr".into(), subtarget: None }];
    assert_eq!(detect_from_config(&cfg, &known).unwrap().unwrap().id(), "armsr");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_detect_missing_file_returns_none() {
    let known = vec![OwrtTarget { board: "armsr".into(), subtarget: None }];
    assert!(detect_from_config(Path::new("/nonexistent/owbm/.config"), &known).unwrap().is_none());
}

#[test]
fn test_archive_paths() {
    let t = OwrtTarget { board: "mediatek".into(), subtarget: Some("filogic".into()) };
    assert_eq!(archive_dir(Path::new("targets"), "immortal", &t), Path::new("targets/immortal/mediatek_filogic"));
    assert_eq!(archive_config(Path::new("targets"), "immortal", &t), Path::new("targets/immortal/mediatek_filogic/.config"));
    assert_eq!(archive_packagelist(Path::new("targets"), "immortal", &t), Path::new("targets/immortal/mediatek_filogic/packagelist.txt"));
}

#[test]
fn test_is_dirty_when_archive_missing() {
    let dir = temp_dir_for_test("dirty-missing");
    let src = dir.join(".config");
    std::fs::write(&src, "a=y\n").unwrap();
    assert!(is_dirty(&src, &dir.join("nope/.config")).unwrap());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_is_dirty_compares_content() {
    let dir = temp_dir_for_test("dirty-cmp");
    let src = dir.join("src.config");
    let arc = dir.join("arc.config");
    std::fs::write(&src, "a=y\n").unwrap();
    std::fs::write(&arc, "a=y\n").unwrap();
    assert!(!is_dirty(&src, &arc).unwrap());
    std::fs::write(&arc, "a=n\n").unwrap();
    assert!(is_dirty(&src, &arc).unwrap());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_is_dirty_when_src_missing() {
    let dir = temp_dir_for_test("dirty-nosrc");
    let arc = dir.join("arc.config");
    std::fs::write(&arc, "a=y\n").unwrap();
    assert!(is_dirty(&dir.join("missing.config"), &arc).unwrap());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_sha256_hex_standard_vectors() {
    assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    assert_eq!(sha256_hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
}

    #[test]
    fn test_parse_makefile_with_spaced_assign() {
        let content = "ARCH := arm\nBOARD := tegra\nSUBTARGETS := generic\n";
        let (board, subs) = parse_board_makefile(content);
        assert_eq!(board.as_deref(), Some("tegra"));
        assert_eq!(subs, vec!["generic".to_string()]);
    }

#[test]
    fn test_parse_target_keys_with_subtarget() {
        let content = "CONFIG_TARGET_mediatek=y\nCONFIG_TARGET_mediatek_filogic=y\nCONFIG_TARGET_DEVICE_mediatek_filogic_DEVICE_x=y\nCONFIG_TARGET_MULTI_PROFILE=y\n";
        let got = parse_target_keys(content);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].id(), "mediatek/filogic");
    }

    #[test]
    fn test_parse_target_keys_board_only() {
        let got = parse_target_keys("CONFIG_TARGET_armsr=y\n");
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].id(), "armsr");
    }

    #[test]
    fn test_detect_anywhere_without_known() {
        let dir = temp_dir_for_test("detect-anywhere");
        let cfg = dir.join(".config");
        std::fs::write(&cfg, "CONFIG_TARGET_x86=y\nCONFIG_TARGET_x86_64=y\n").unwrap();
        assert_eq!(detect_from_config_anywhere(&cfg).unwrap().unwrap().id(), "x86/64");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_scan_derives_subtargets_from_target_mk() {
        let dir = temp_dir_for_test("scan-derived");
        let src = dir.join("src");
        let armsr = src.join("target/linux/armsr");
        std::fs::create_dir_all(armsr.join("armv7")).unwrap();
        std::fs::create_dir_all(armsr.join("armv8")).unwrap();
        std::fs::write(armsr.join("Makefile"), "BOARD:=armsr\n").unwrap();
        std::fs::write(armsr.join("armv7/target.mk"), "DEFAULT_PACKAGES+=x\n").unwrap();
        std::fs::write(armsr.join("armv8/target.mk"), "DEFAULT_PACKAGES+=y\n").unwrap();
        let got = scan_owrt_targets(&src).unwrap();
        assert_eq!(got.iter().map(|t| t.id()).collect::<Vec<_>>(), vec!["armsr/armv7", "armsr/armv8"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_fmt_utc_known_value() {
        assert_eq!(fmt_utc(0), "19700101-000000");
        assert_eq!(fmt_utc(1700000000), "20231114-221320");
    }

    // OWBM_TEST_APPEND_POINT
}
