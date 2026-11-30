use anyhow::{bail, Result};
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
}
