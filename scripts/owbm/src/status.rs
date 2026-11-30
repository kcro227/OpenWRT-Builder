use anyhow::{Context, Result};
use colored::*;
use std::path::{Path, PathBuf};

use crate::app::{CONFIG_FILE, SRCS_DIR, TARGETS_DIR};
use crate::owrt::{archive_config, is_dirty, OwrtTarget};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusFormat {
    Human,
    Shell,
    Json,
}

pub fn firmware_suffixes() -> &'static [&'static str] {
    &["-sysupgrade.bin", "-sysupgrade.itb", "-sysupgrade.img.gz", "-efi.img.gz"]
}

pub fn find_firmware(src_dir: &Path, t: &OwrtTarget) -> Option<PathBuf> {
    let dir = src_dir.join("bin").join("targets").join(t.bin_rel_path());
    if !dir.is_dir() {
        return None;
    }
    let suffixes = firmware_suffixes();
    let mut best: Option<(std::time::SystemTime, String, PathBuf)> = None;
    for entry in std::fs::read_dir(&dir).ok()?.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = match path.file_name().and_then(|n| n.to_str()) {
            Some(n) => n.to_string(),
            None => continue,
        };
        if !suffixes.iter().any(|s| name.ends_with(s)) {
            continue;
        }
        let mtime = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .unwrap_or(std::time::UNIX_EPOCH);
        if best
            .as_ref()
            .map(|(b, n, _)| (mtime, name.as_str()) > (*b, n.as_str()))
            .unwrap_or(true)
        {
            best = Some((mtime, name, path));
        }
    }
    best.map(|(_, _, p)| p)
}

pub fn status_fields_at(project_root: &Path) -> Result<Vec<(String, String)>> {
    let root_cfg = project_root.join(CONFIG_FILE);
    let owbm = crate::config::read_current_target(&root_cfg)?.unwrap_or_default();
    let owrt = crate::config::read_owrt_target_from(&root_cfg)?;
    let src_dir = project_root.join(SRCS_DIR).join(&owbm);
    let src_cfg = src_dir.join(CONFIG_FILE);

    let mut out: Vec<(String, String)> = Vec::new();
    out.push(("OWBM_TARGET".to_string(), owbm.clone()));
    out.push((
        "OWRT_TARGET".to_string(),
        owrt.as_ref().map(|t| t.id()).unwrap_or_default(),
    ));
    out.push(("SRC_DIR".to_string(), src_dir.display().to_string()));
    out.push(("SRC_CONFIG".to_string(), src_cfg.display().to_string()));

    let (archive, dirty) = match &owrt {
        Some(t) => {
            let arc = archive_config(&project_root.join(TARGETS_DIR), &owbm, t);
            let d = is_dirty(&src_cfg, &arc)?;
            (arc.display().to_string(), d.to_string())
        }
        None => (String::new(), "true".to_string()),
    };
    out.push(("ARCHIVE_CONFIG".to_string(), archive));
    out.push(("DIRTY".to_string(), dirty));

    let fw = owrt.as_ref().and_then(|t| find_firmware(&src_dir, t));
    out.push((
        "FIRMWARE".to_string(),
        fw.as_ref().map(|p| p.display().to_string()).unwrap_or_default(),
    ));
    let fw_time = fw
        .as_ref()
        .and_then(|p| std::fs::metadata(p).ok())
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs().to_string())
        .unwrap_or_default();
    out.push(("FIRMWARE_TIME".to_string(), fw_time));
    Ok(out)
}

pub fn status(fmt: StatusFormat) -> Result<()> {
    let root = std::env::current_dir().context("无法获取当前工作目录")?;
    let fields = status_fields_at(&root)?;
    match fmt {
        StatusFormat::Shell => {
            for (k, v) in &fields {
                println!("{}={}", k, v);
            }
        }
        StatusFormat::Json => {
            let mut map = serde_json::Map::new();
            for (k, v) in &fields {
                map.insert(k.to_lowercase(), serde_json::Value::String(v.clone()));
            }
            println!("{}", serde_json::Value::Object(map));
        }
        StatusFormat::Human => {
            for (k, v) in &fields {
                let value = match (k.as_str(), v.is_empty()) {
                    ("FIRMWARE", true) => "未找到（尚未编译？）".to_string(),
                    ("FIRMWARE_TIME", false) => match v.parse::<u64>() {
                        Ok(secs) => format!("{} UTC", crate::owrt::fmt_utc(secs)),
                        Err(_) => v.clone(),
                    },
                    (_, true) => "-".to_string(),
                    _ => v.clone(),
                };
                println!("{:14} {}", format!("{}:", k.to_lowercase()).cyan(), value);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::owrt::{temp_dir_for_test, OwrtTarget};

    #[test]
    fn test_find_firmware_itb() {
        let dir = temp_dir_for_test("fw-itb");
        let bin = dir.join("bin/targets/mediatek/filogic");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("immortalwrt-mediatek-filogic-n60-pro-squashfs-sysupgrade.itb"), "x").unwrap();
        let t = OwrtTarget { board: "mediatek".into(), subtarget: Some("filogic".into()) };
        let got = find_firmware(&dir, &t).unwrap();
        assert!(got.file_name().unwrap().to_string_lossy().ends_with(".itb"));
        let _ = std::fs::remove_dir_all(&dir);
    }
    
    #[test]
    fn test_firmware_path_without_subtarget() {
        let dir = temp_dir_for_test("fw-nosub");
        let bin = dir.join("bin/targets/armsr");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("openwrt-armsr-armv8-generic-squashfs-sysupgrade.img.gz"), "x").unwrap();
        let t = OwrtTarget { board: "armsr".into(), subtarget: None };
        assert!(find_firmware(&dir, &t).unwrap().ends_with("openwrt-armsr-armv8-generic-squashfs-sysupgrade.img.gz"));
        let _ = std::fs::remove_dir_all(&dir);
    }
    
    #[test]
    fn test_find_firmware_ignores_other_subtarget() {
        let dir = temp_dir_for_test("fw-other");
        let bin = dir.join("bin/targets/rockchip/armv8");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("x-squashfs-sysupgrade.img.gz"), "x").unwrap();
        let t = OwrtTarget { board: "mediatek".into(), subtarget: Some("filogic".into()) };
        assert!(find_firmware(&dir, &t).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

