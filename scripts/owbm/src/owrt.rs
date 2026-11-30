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

pub fn parse_board_makefile(content: &str) -> (Option<String>, Vec<String>) {
    let mut board = None;
    let mut subs: Vec<String> = Vec::new();
    for raw in content.lines() {
        let line = raw.trim();
        if board.is_none() {
            for pfx in ["BOARD:=", "BOARD=", "BOARD ="] {
                if let Some(v) = line.strip_prefix(pfx) {
                    let v = v.trim();
                    if !v.is_empty() {
                        board = Some(v.to_string());
                    }
                    break;
                }
            }
        }
        for pfx in ["SUBTARGETS:=", "SUBTARGETS=", "SUBTARGETS ="] {
            if let Some(v) = line.strip_prefix(pfx) {
                subs = v.split_whitespace().map(|s| s.to_string()).collect();
                break;
            }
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
            eprintln!("警告: {} 没有 Makefile，跳过", dir.display());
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
            out.push(OwrtTarget { board, subtarget: None });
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

    // OWBM_TEST_APPEND_POINT
}
