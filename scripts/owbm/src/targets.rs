use anyhow::{Context, Result};
use colored::*;
use dialoguer::{Confirm, Select, theme::ColorfulTheme};
use serde::{Deserialize, Serialize};
use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process;

use crate::app::{CONFIG_FILE, CONFIG_SRC_KEY, CONFIG_TARGET_KEY, SourceConfig, SRCS_DIR, TARGETS_DIR};
use crate::build::run_make;
use crate::config::{ensure_dir_exists, get_current_owrt_target, get_current_target, read_owrt_target_from, read_targets, set_owrt_target_in, update_config};
use crate::owrt::{archive_config, detect_from_config, is_dirty, scan_owrt_targets, OwrtTarget};
use crate::packages::ensure_feed_config_file;

#[derive(Debug, Serialize, Deserialize)]
struct ExportManifest {
    version: u32,
    package_config: String,
    targets: Vec<String>,
}

fn copy_dir_all(src: &Path, dst: &Path) -> Result<()> {
    if !src.exists() {
        anyhow::bail!("模板目录 '{}' 不存在", src.display());
    }
    fs::create_dir_all(dst).context("创建目标目录失败")?;

    for entry in fs::read_dir(src).context("读取模板目录失败")? {
        let entry = entry.context("读取模板目录项失败")?;
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        let file_type = entry.file_type().context("读取目录项类型失败")?;

        if file_type.is_dir() {
            copy_dir_all(&src_path, &dst_path)?;
        } else {
            fs::copy(&src_path, &dst_path).with_context(|| {
                format!("复制 '{}' 到 '{}' 失败", src_path.display(), dst_path.display())
            })?;
        }
    }

    Ok(())
}

fn remove_config_key(key: &str) -> Result<()> {
    let config_path = env::current_dir().context("无法获取当前工作目录")?.join(CONFIG_FILE);
    if !config_path.exists() {
        return Ok(());
    }

    let content = fs::read_to_string(&config_path).context("读取 .config 失败")?;
    let lines: Vec<String> = content.lines().map(String::from).collect();
    let filtered: Vec<String> = lines
        .into_iter()
        .filter(|line| !(line.starts_with(key) && line.contains('=')))
        .collect();

    let mut file = fs::File::create(config_path).context("写入 .config 失败")?;
    for line in filtered {
        writeln!(file, "{}", line).context("写入 .config 失败")?;
    }

    Ok(())
}

pub fn list_targets<P: AsRef<Path>>(path: P) -> Result<()> {
    let path = path.as_ref();
    ensure_dir_exists(path)?;

    let targets = read_targets(path)?;
    if targets.is_empty() {
        println!("{}", "没有找到任何目标。".yellow());
    } else {
        println!("{}", "可用的编译目标:".cyan());
        for target in targets {
            println!("  {}", target.green());
        }
    }
    Ok(())
}

pub fn target_add(name: &str) -> Result<()> {
    let target_name = name.trim();
    if target_name.is_empty() {
        anyhow::bail!("目标名称不能为空");
    }

    let target_dir = Path::new(TARGETS_DIR).join(target_name);
    if target_dir.exists() {
        anyhow::bail!("目标 '{}' 已存在", target_name);
    }

    let template_dir = Path::new(TARGETS_DIR).join("default");
    if template_dir.exists() {
        copy_dir_all(&template_dir, &target_dir).with_context(|| {
            format!("从模板目录 '{}' 复制到新目标 '{}' 失败", template_dir.display(), target_dir.display())
        })?;
    } else {
        fs::create_dir_all(target_dir.join("custom")).context("创建目标自定义脚本目录失败")?;
        fs::create_dir_all(target_dir.join("resource")).context("创建目标 resource 目录失败")?;
        fs::create_dir_all(target_dir.join("resources")).context("创建目标 resources 目录失败")?;

        let template = SourceConfig {
            url: "https://github.com/example/repo.git".to_string(),
            revision: "main".to_string(),
        };
        let template_content = serde_json::to_string_pretty(&template).context("序列化 target template 失败")?;
        fs::write(target_dir.join("source.json"), template_content).context("写入 source.json 失败")?;

        let package_template = "# 按需添加包名，一行一个\n# 例如：\n# qmodem\n# openclash\n";
        fs::write(target_dir.join("packagelist.txt"), package_template).context("写入 packagelist.txt 失败")?;
    }

    println!("{}", format!("已创建新目标: {}", target_name).green());
    println!("{}", format!("模板来源: {}", template_dir.display()).cyan());
    println!("{}", format!("请编辑 {} 里的 source.json 和 packagelist.txt", target_dir.display()).cyan());
    Ok(())
}

pub fn target_remove(name: &str) -> Result<()> {
    let target_name = name.trim();
    if target_name.is_empty() {
        anyhow::bail!("目标名称不能为空");
    }
    if target_name == "default" {
        anyhow::bail!("不能删除模板目标 'default'");
    }

    let target_dir = Path::new(TARGETS_DIR).join(target_name);
    if !target_dir.exists() {
        anyhow::bail!("目标 '{}' 不存在", target_name);
    }

    println!("{}", format!("正在删除目标 '{}' ...", target_name).yellow());
    fs::remove_dir_all(&target_dir).with_context(|| format!("删除目标目录 '{}' 失败", target_dir.display()))?;

    let current_target = crate::config::read_current_target(&env::current_dir().context("无法获取当前工作目录")?.join(CONFIG_FILE))?;
    if current_target.as_deref() == Some(target_name) {
        remove_config_key(CONFIG_TARGET_KEY)?;
        println!("{}", "当前目标已从 .config 中移除。".yellow());
    }

    let src_dir = Path::new(SRCS_DIR).join(target_name);
    if src_dir.exists() {
        fs::remove_dir_all(&src_dir).with_context(|| format!("删除源码目录 '{}' 失败", src_dir.display()))?;
    }

    println!("{}", format!("已删除目标: {}", target_name).green());
    Ok(())
}

pub fn export_targets(output: &str) -> Result<()> {
    let export_root = Path::new(output);
    if export_root.exists() && export_root.is_file() {
        anyhow::bail!("导出路径 '{}' 不能是文件", export_root.display());
    }
    if export_root.exists() {
        fs::remove_dir_all(export_root).context("清理已有导出目录失败")?;
    }
    fs::create_dir_all(export_root).context("创建导出目录失败")?;

    let package_src = ensure_feed_config_file()?;

    let target_root = Path::new(TARGETS_DIR);
    let mut target_names = Vec::new();
    if target_root.exists() {
        for entry in fs::read_dir(target_root).context("读取目标目录失败")? {
            let entry = entry.context("读取目标目录项失败")?;
            let file_type = entry.file_type().context("读取目标目录项类型失败")?;
            if file_type.is_dir() {
                if let Some(name) = entry.file_name().to_str() {
                    if name != "default" {
                        target_names.push(name.to_string());
                    }
                }
            }
        }
    }

    let packages_dir = export_root.join("packages");
    fs::create_dir_all(&packages_dir).context("创建 packages 导出目录失败")?;
    fs::copy(&package_src, packages_dir.join("feeds.config")).with_context(|| {
        format!("复制 '{}' 到 '{}' 失败", package_src.display(), packages_dir.join("feeds.config").display())
    })?;

    let export_targets_dir = export_root.join("targets");
    fs::create_dir_all(&export_targets_dir).context("创建 targets 导出目录失败")?;
    for name in &target_names {
        let src_dir = target_root.join(name);
        let dst_dir = export_targets_dir.join(name);
        copy_dir_all(&src_dir, &dst_dir).with_context(|| {
            format!("导出目标 '{}' 失败", name)
        })?;
    }

    let manifest = ExportManifest {
        version: 1,
        package_config: "packages/feeds.config".to_string(),
        targets: target_names,
    };
    let manifest_path = export_root.join("manifest.json");
    let manifest_content = serde_json::to_string_pretty(&manifest).context("序列化导出清单失败")?;
    fs::write(&manifest_path, manifest_content).context("写入导出清单失败")?;

    println!("{}", format!("已导出自定义配置到 {}", export_root.display()).green());
    Ok(())
}

pub fn import_targets(input: &str) -> Result<()> {
    let import_root = Path::new(input);
    if !import_root.exists() {
        anyhow::bail!("导入目录 '{}' 不存在", import_root.display());
    }
    let manifest_path = import_root.join("manifest.json");
    if !manifest_path.exists() {
        anyhow::bail!("导入目录 '{}' 中没有 manifest.json，无法恢复配置", import_root.display());
    }

    let manifest: ExportManifest = serde_json::from_str(&fs::read_to_string(&manifest_path).context("读取导出清单失败")?)
        .context("解析导出清单失败")?;

    let package_src = import_root.join(&manifest.package_config);
    if !package_src.exists() {
        anyhow::bail!("导入目录中缺少包源配置文件 '{}'", package_src.display());
    }
    let package_dst = Path::new("packages").join("feeds.config");
    if let Some(parent) = package_dst.parent() {
        fs::create_dir_all(parent).context("创建 packages 目录失败")?;
    }
    fs::copy(&package_src, &package_dst).with_context(|| {
        format!("复制 '{}' 到 '{}' 失败", package_src.display(), package_dst.display())
    })?;

    let target_root = Path::new(TARGETS_DIR);
    let import_targets_dir = import_root.join("targets");
    if import_targets_dir.exists() {
        for target_name in &manifest.targets {
            let src_dir = import_targets_dir.join(target_name);
            let dst_dir = target_root.join(target_name);
            if dst_dir.exists() {
                println!("{}", format!("目标 '{}' 已存在，覆盖旧副本。", target_name).yellow());
                fs::remove_dir_all(&dst_dir).with_context(|| format!("删除旧目标 '{}' 失败", dst_dir.display()))?;
            }
            copy_dir_all(&src_dir, &dst_dir).with_context(|| {
                format!("导入目标 '{}' 失败", target_name)
            })?;
        }
    }

    println!("{}", format!("已从 {} 导入自定义配置。", import_root.display()).green());
    Ok(())
}

pub fn target_init() -> Result<()> {
    let target = get_current_target()?;
    println!("{}", format!("当前目标: {}", target).cyan());

    let target_dir = Path::new(TARGETS_DIR).join(&target);
    if !target_dir.exists() {
        anyhow::bail!("目标目录 '{}' 不存在", target_dir.display());
    }

    let source_json_path = target_dir.join("source.json");
    let source_config: SourceConfig = if source_json_path.exists() {
        let content = fs::read_to_string(&source_json_path).context("读取 source.json 失败")?;
        serde_json::from_str(&content).context("解析 source.json 失败")?
    } else {
        println!("{}", "source.json 不存在，正在创建模板...".yellow());
        let template = SourceConfig {
            url: "https://github.com/example/repo.git".to_string(),
            revision: "main".to_string(),
        };
        let template_content = serde_json::to_string_pretty(&template).context("序列化 source.json 模板失败")?;
        fs::write(&source_json_path, &template_content).context("写入 source.json 失败")?;
        println!("{}", format!("模板已创建: {}", source_json_path.display()).green());
        println!("{}", "请编辑该文件，填入正确的 URL 和 revision，然后再次运行 owbm target init".cyan());
        return Ok(());
    };

    let src_value = format!("{};{}", source_config.url, source_config.revision);
    update_config(CONFIG_SRC_KEY, &src_value)?;
    println!("{}", format!("已更新 .config 中的 {}={}", CONFIG_SRC_KEY, src_value).green());

    download_source(&target, &source_config)?;

    let root = env::current_dir().context("无法获取当前工作目录")?;
    let targets_dir = root.join(TARGETS_DIR);
    if let Some(t) = get_current_owrt_target()? {
        let arc = archive_config(&targets_dir, &target, &t);
        let dst = root.join(SRCS_DIR).join(&target).join(CONFIG_FILE);
        if arc.is_file() {
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(&arc, &dst)?;
            println!("{}", format!("已把 {} 的存档载入新源码树。", t.id()).green());
        } else {
            println!(
                "{}",
                format!(
                    "源码已就绪；{} 还没有存档，请 owbm target config 配置后执行 owbm target save。",
                    t.id()
                )
                .yellow()
            );
        }
        let seed = targets_dir.join(&target).join("packagelist.txt");
        let dst_pl = crate::owrt::archive_packagelist(&targets_dir, &target, &t);
        if seed.is_file() && !dst_pl.exists() {
            if let Some(parent) = dst_pl.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(&seed, &dst_pl)?;
            println!("{}", format!("已复制 packagelist 到 {}", dst_pl.display()).green());
        }
    } else {
        println!("{}", "源码已就绪，请用 owbm select 选择 OpenWrt target。".yellow());
    }
    Ok(())
}

pub fn target_update() -> Result<()> {
    let target = get_current_target()?;
    println!("{}", format!("当前目标: {}", target).cyan());

    let src_dir = Path::new(SRCS_DIR).join(&target);
    if !src_dir.exists() {
        anyhow::bail!("源码目录 '{}' 不存在，请先运行 owbm target init", src_dir.display());
    }

    println!("{}", format!("正在更新 {} 的源码...", target).cyan());

    let output = process::Command::new("git")
        .arg("-C")
        .arg(&src_dir)
        .arg("rev-parse")
        .arg("--abbrev-ref")
        .arg("HEAD")
        .output()
        .context("获取 git 当前分支名失败")?;
    if !output.status.success() {
        anyhow::bail!("无法获取当前分支名: git rev-parse 返回非零状态");
    }
    let current_branch = String::from_utf8_lossy(&output.stdout).trim().to_string();

    let status = process::Command::new("git")
        .arg("-C")
        .arg(&src_dir)
        .arg("pull")
        .arg("--ff-only")
        .status()
        .context("执行 git pull 失败")?;

    if status.success() {
        println!("{}", "源码更新完成。".green());
        return Ok(());
    }

    println!("{}", "git pull 失败，可能因为本地有未提交的更改或存在冲突。".yellow());
    let items = vec![
        "储藏本地更改后重试 (git stash + pull)",
        "强制拉取并丢弃本地更改 (git reset --hard)",
        "取消更新",
    ];
    let selection = Select::with_theme(&ColorfulTheme::default())
        .with_prompt("请选择处理方式")
        .items(&items)
        .default(0)
        .interact()
        .context("交互式选择失败")?;

    match selection {
        0 => {
            println!("{}", "正在储藏本地更改...".cyan());
            let stash_status = process::Command::new("git")
                .arg("-C")
                .arg(&src_dir)
                .arg("stash")
                .status()
                .context("git stash 执行失败")?;
            if !stash_status.success() {
                anyhow::bail!("git stash 失败");
            }

            println!("{}", "正在重新拉取...".cyan());
            let pull_status = process::Command::new("git")
                .arg("-C")
                .arg(&src_dir)
                .arg("pull")
                .arg("--ff-only")
                .status()
                .context("git pull 执行失败")?;
            if !pull_status.success() {
                anyhow::bail!("储藏后 git pull 仍然失败");
            }

            let pop_stash = Confirm::with_theme(&ColorfulTheme::default())
                .with_prompt("拉取成功。是否恢复之前储藏的本地更改？")
                .default(true)
                .interact()
                .context("交互式选择失败")?;
            if pop_stash {
                let pop_status = process::Command::new("git")
                    .arg("-C")
                    .arg(&src_dir)
                    .arg("stash")
                    .arg("pop")
                    .status()
                    .context("git stash pop 执行失败")?;
                if !pop_status.success() {
                    println!("{}", "警告: git stash pop 失败，可能存在冲突，请手动处理。".yellow());
                }
            }
            println!("{}", "源码更新完成。".green());
        }
        1 => {
            println!("{}", "正在强制拉取（将丢弃所有本地更改）...".yellow());
            let fetch_status = process::Command::new("git")
                .arg("-C")
                .arg(&src_dir)
                .arg("fetch")
                .arg("origin")
                .status()
                .context("git fetch origin 执行失败")?;
            if !fetch_status.success() {
                anyhow::bail!("git fetch origin 失败");
            }

            let reset_status = process::Command::new("git")
                .arg("-C")
                .arg(&src_dir)
                .arg("reset")
                .arg("--hard")
                .arg(format!("origin/{}", current_branch))
                .status()
                .context("git reset --hard 执行失败")?;
            if !reset_status.success() {
                anyhow::bail!("git reset --hard origin/{} 失败", current_branch);
            }
            println!("{}", "强制拉取完成。".green());
        }
        2 => {
            println!("{}", "已取消更新。".yellow());
            return Ok(());
        }
        _ => unreachable!(),
    }

    Ok(())
}

pub fn target_config() -> Result<()> {
    let target = get_current_target()?;
    let args: Vec<String> = env::args().collect();
    let extra_args: Vec<String> = args.iter().skip(3).cloned().collect();
    let mut make_args = vec!["menuconfig".to_string()];
    make_args.extend(extra_args);
    run_make(&target, &make_args)?;
    Ok(())
}

pub fn target_download() -> Result<()> {
    let target = get_current_target()?;
    let args: Vec<String> = env::args().collect();
    let extra_args: Vec<String> = args.iter().skip(3).cloned().collect();
    let mut make_args = vec!["download".to_string()];
    make_args.extend(extra_args);
    run_make(&target, &make_args)?;
    Ok(())
}

pub fn target_clean() -> Result<()> {
    let target = get_current_target()?;
    let args: Vec<String> = env::args().collect();
    let extra_args: Vec<String> = args.iter().skip(3).cloned().collect();
    let mut make_args = vec!["clean".to_string()];
    make_args.extend(extra_args);
    run_make(&target, &make_args)?;
    Ok(())
}

pub fn target_distclean() -> Result<()> {
    let target = get_current_target()?;
    let args: Vec<String> = env::args().collect();
    let extra_args: Vec<String> = args.iter().skip(3).cloned().collect();
    let mut make_args = vec!["distclean".to_string()];
    make_args.extend(extra_args);
    run_make(&target, &make_args)?;
    Ok(())
}

pub fn target_feed() -> Result<()> {
    crate::build::target_feed()
}

pub fn download_source(target: &str, config: &SourceConfig) -> Result<()> {
    let src_dir = Path::new(SRCS_DIR).join(target);
    if src_dir.exists() {
        let confirm = Confirm::with_theme(&ColorfulTheme::default())
            .with_prompt(format!("目录 '{}' 已存在，是否删除并重新克隆？", src_dir.display()))
            .interact()?;
        if confirm {
            fs::remove_dir_all(&src_dir)?;
        } else {
            println!("{}", "取消下载。".yellow());
            return Ok(());
        }
    }

    if let Some(parent) = src_dir.parent() {
        if !parent.exists() {
            fs::create_dir_all(parent)?;
        }
    }

    println!(
        "{}",
        format!("正在浅克隆 {} (分支/标签: {}) 到 {}...", config.url, config.revision, src_dir.display()).cyan()
    );
    let status = process::Command::new("git")
        .arg("clone")
        .arg("--depth")
        .arg("1")
        .arg("--branch")
        .arg(&config.revision)
        .arg(&config.url)
        .arg(&src_dir)
        .status()?;
    if !status.success() {
        anyhow::bail!("git clone --branch {} 失败", config.revision);
    }

    println!("{}", "源码下载完成。".green());
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwitchDecision {
    Save,
    Discard,
    Cancel,
}

#[derive(Debug, PartialEq, Eq)]
pub enum SwitchOutcome {
    Switched,
    BackedUp(PathBuf),
    NoArchive,
    Cancelled,
}

fn backup_path(src_dir: &Path, current: Option<&OwrtTarget>, target: &OwrtTarget) -> PathBuf {
    let old_name = current
        .map(|t| t.dir_name())
        .unwrap_or_else(|| target.dir_name());
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let stamp = crate::owrt::fmt_utc(now.as_secs());
    let mut path = src_dir.join(format!(".config.bak-{}-{}", old_name, stamp));
    if path.exists() {
        path = src_dir.join(format!(
            ".config.bak-{}-{}-{:09}",
            old_name,
            stamp,
            now.subsec_nanos()
        ));
    }
    path
}

pub fn switch_to_at(
    project_root: &Path,
    owbm: &str,
    target: &OwrtTarget,
    decision: Option<SwitchDecision>,
) -> Result<SwitchOutcome> {
    let targets_dir = project_root.join(TARGETS_DIR);
    let src_dir = project_root.join(SRCS_DIR).join(owbm);
    let src_cfg = src_dir.join(CONFIG_FILE);
    let root_cfg = project_root.join(CONFIG_FILE);

    let (current, dirty) = eval_switch_state(project_root, owbm, target)?;
    let prev_src: Option<Vec<u8>> = if src_cfg.is_file() {
        Some(fs::read(&src_cfg)?)
    } else {
        None
    };

    if dirty {
        let label = current
            .as_ref()
            .map(|t| t.id())
            .unwrap_or_else(|| target.id());
        match decision {
            None => anyhow::bail!(
                "当前 .config 未保存（与 {} 的存档不一致），请用 --save 保存或 --force 放弃",
                label
            ),
            Some(SwitchDecision::Cancel) => return Ok(SwitchOutcome::Cancelled),
            Some(SwitchDecision::Save) => {
                let real = crate::owrt::detect_from_config_anywhere(&src_cfg)?.ok_or_else(|| {
                    anyhow::anyhow!(
                        "{} 里识别不出唯一的 OpenWrt target，未做任何修改；请先在该源码树里选好 target",
                        src_cfg.display()
                    )
                })?;
                let arc = archive_config(&targets_dir, owbm, &real);
                if let Some(parent) = arc.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::copy(&src_cfg, &arc)?;
                set_owrt_target_in(&root_cfg, &real)?;
                println!(
                    "{}",
                    format!("已按 .config 内容（{}）保存到 {}", real.id(), arc.display()).green()
                );
                if let Some(cur) = &current {
                    if cur != &real {
                        println!(
                            "{}",
                            format!(
                                "注意：状态里是 {}，但 .config 内容其实是 {}；已按内容存到 {} 并把状态更新为它。",
                                cur.id(),
                                real.id(),
                                real.id()
                            )
                            .yellow()
                        );
                    }
                }
            }
            Some(SwitchDecision::Discard) => {}
        }
    }

    let new_arc = archive_config(&targets_dir, owbm, target);
    let outcome = if new_arc.is_file() {
        if let Some(parent) = src_cfg.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(&new_arc, &src_cfg)?;
        SwitchOutcome::Switched
    } else if src_cfg.is_file() {
        let bak = backup_path(&src_dir, current.as_ref(), target);
        fs::rename(&src_cfg, &bak)?;
        SwitchOutcome::BackedUp(bak)
    } else {
        SwitchOutcome::NoArchive
    };

    if let Err(err) = set_owrt_target_in(&root_cfg, target) {
        match &prev_src {
            Some(bytes) => {
                let _ = fs::write(&src_cfg, bytes);
            }
            None => {
                let _ = fs::remove_file(&src_cfg);
            }
        }
        return Err(err.context("写入状态失败，已回滚源码树 .config"));
    }

    Ok(outcome)
}
pub(crate) fn ask_decision() -> Result<SwitchDecision> {
    let items = vec!["保存并切换", "不保存直接切换", "取消"];
    let sel = Select::with_theme(&ColorfulTheme::default())
        .with_prompt("当前 .config 未保存")
        .items(&items)
        .default(0)
        .interact()
        .context("交互式选择失败")?;
    Ok(match sel {
        0 => SwitchDecision::Save,
        1 => SwitchDecision::Discard,
        _ => SwitchDecision::Cancel,
    })
}

pub(crate) fn eval_switch_state(
    project_root: &Path,
    owbm: &str,
    target: &OwrtTarget,
) -> Result<(Option<OwrtTarget>, bool)> {
    let targets_dir = project_root.join(TARGETS_DIR);
    let src_cfg = project_root.join(SRCS_DIR).join(owbm).join(CONFIG_FILE);
    let root_cfg = project_root.join(CONFIG_FILE);

    let current = read_owrt_target_from(&root_cfg)?;
    let dirty = if src_cfg.is_file() {
        let reference = current.clone().unwrap_or_else(|| target.clone());
        let arc = archive_config(&targets_dir, owbm, &reference);
        if current.is_some() || arc.is_file() {
            is_dirty(&src_cfg, &arc)?
        } else {
            false
        }
    } else {
        false
    };
    Ok((current, dirty))
}

pub fn save_archive_at(
    project_root: &Path,
    owbm: &str,
    known: &[OwrtTarget],
) -> Result<OwrtTarget> {
    let src_cfg = project_root.join(SRCS_DIR).join(owbm).join(CONFIG_FILE);
    if !src_cfg.is_file() {
        anyhow::bail!("{} 不存在，请先 owbm target config 生成配置", src_cfg.display());
    }
    let real = detect_from_config(&src_cfg, known)?.ok_or_else(|| {
        anyhow::anyhow!("{} 里识别不出唯一的 OpenWrt target，请先在该源码树里选好 target", src_cfg.display())
    })?;
    let arc = archive_config(&project_root.join(TARGETS_DIR), owbm, &real);
    if let Some(parent) = arc.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::copy(&src_cfg, &arc)?;
    set_owrt_target_in(&project_root.join(CONFIG_FILE), &real)?;
    Ok(real)
}

pub fn list_rows_at(
    targets_dir: &Path,
    owbm: &str,
    known: &[OwrtTarget],
    current: Option<&OwrtTarget>,
) -> Vec<(String, bool, bool)> {
    known
        .iter()
        .map(|t| {
            (
                t.id(),
                archive_config(targets_dir, owbm, t).is_file(),
                current == Some(t),
            )
        })
        .collect()
}

fn ensure_migrated(root: &Path, owbm: &str, known: &[OwrtTarget]) -> Result<()> {
    let report = crate::config::migrate_owrt_state(root, owbm, known)?;
    if let Some(t) = &report.detected {
        println!("{}", format!("已识别当前 OpenWrt target: {}", t.id()).green());
    }
    if report.seeded_packagelist {
        println!("{}", "已把 packagelist.txt 复制到该 target 目录。".green());
    }
    if report.stripped > 0 {
        println!(
            "{}",
            format!(
                "已从根 .config 移除 {} 条 CONFIG_PACKAGE_*（原文件已备份）。",
                report.stripped
            )
            .yellow()
        );
    }
    Ok(())
}

pub fn target_use(input: &str, save: bool, force: bool) -> Result<()> {
    if save && force {
        anyhow::bail!("--save 与 --force 不能同时使用");
    }
    let root = env::current_dir().context("无法获取当前工作目录")?;
    let owbm = get_current_target()?;
    let src_dir = root.join(SRCS_DIR).join(&owbm);
    if !src_dir.is_dir() {
        anyhow::bail!("源码目录 {} 不存在，请先 owbm target init", src_dir.display());
    }
    let known = scan_owrt_targets(&src_dir)?;
    ensure_migrated(&root, &owbm, &known)?;
    let target = OwrtTarget::resolve(input, &known)?;
    let decision = if save {
        Some(SwitchDecision::Save)
    } else if force {
        Some(SwitchDecision::Discard)
    } else {
        None
    };
    match switch_to_at(&root, &owbm, &target, decision)? {
        SwitchOutcome::Switched => {
            println!("{}", format!("已切换到 {} 并载入存档。", target.id()).green())
        }
        SwitchOutcome::BackedUp(p) => println!(
            "{}",
            format!(
                "已切换到 {}；原 .config 备份为 {}。该 target 还没有存档，menuconfig 后请执行 owbm target save。",
                target.id(),
                p.display()
            )
            .yellow()
        ),
        SwitchOutcome::NoArchive => println!(
            "{}",
            format!(
                "已切换到 {}；该 target 还没有存档，menuconfig 后请执行 owbm target save。",
                target.id()
            )
            .yellow()
        ),
        SwitchOutcome::Cancelled => println!("{}", "已取消切换。".yellow()),
    }
    Ok(())
}

pub fn target_save() -> Result<()> {
    let root = env::current_dir().context("无法获取当前工作目录")?;
    let owbm = get_current_target()?;
    let known = scan_owrt_targets(&root.join(SRCS_DIR).join(&owbm))?;
    let state = get_current_owrt_target()?;
    let saved = save_archive_at(&root, &owbm, &known)?;
    if let Some(st) = &state {
        if st != &saved {
            println!(
                "{}",
                format!(
                    "注意：状态里是 {}，但 .config 内容其实是 {}；已按内容存到该 target 并把状态更新为它。",
                    st.id(),
                    saved.id()
                )
                .yellow()
            );
        }
    }
    let arc = archive_config(&root.join(TARGETS_DIR), &owbm, &saved);
    println!("{}", format!("已保存存档: {}", arc.display()).green());
    Ok(())
}

pub fn target_load(input: Option<&str>) -> Result<()> {
    let root = env::current_dir().context("无法获取当前工作目录")?;
    let owbm = get_current_target()?;
    let known = scan_owrt_targets(&root.join(SRCS_DIR).join(&owbm))?;
    let target = match input {
        Some(s) => OwrtTarget::resolve(s, &known)?,
        None => get_current_owrt_target()?.ok_or_else(|| {
            anyhow::anyhow!("还没有选过 OpenWrt target，请先 owbm target use <target>")
        })?,
    };
    let arc = archive_config(&root.join(TARGETS_DIR), &owbm, &target);
    if !arc.is_file() {
        anyhow::bail!(
            "{} 还没有存档（{} 不存在），请先 menuconfig 后 owbm target save",
            target.id(),
            arc.display()
        );
    }
    let (_, dirty) = eval_switch_state(&root, &owbm, &target)?;
    if dirty {
        match ask_decision()? {
            SwitchDecision::Cancel => {
                println!("{}", "已取消载入。".yellow());
                return Ok(());
            }
            SwitchDecision::Save => target_save()?,
            SwitchDecision::Discard => {}
        }
    }
    let src_cfg = root.join(SRCS_DIR).join(&owbm).join(CONFIG_FILE);
    if let Some(parent) = src_cfg.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::copy(&arc, &src_cfg)?;
    set_owrt_target_in(&root.join(CONFIG_FILE), &target)?;
    println!("{}", format!("已把 {} 的存档载入 {}", target.id(), src_cfg.display()).green());
    Ok(())
}

pub fn target_list(plain: bool) -> Result<()> {
    let root = env::current_dir().context("无法获取当前工作目录")?;
    let owbm = get_current_target()?;
    let src_dir = root.join(SRCS_DIR).join(&owbm);
    if !src_dir.is_dir() {
        anyhow::bail!("源码目录 {} 不存在，请先 owbm target init", src_dir.display());
    }
    let known = scan_owrt_targets(&src_dir)?;
    if known.is_empty() {
        anyhow::bail!("{} 里扫不到任何 OpenWrt target", src_dir.display());
    }
    let current = get_current_owrt_target()?;
    let rows = list_rows_at(&root.join(TARGETS_DIR), &owbm, &known, current.as_ref());
    if plain {
        for (id, _, _) in rows {
            println!("{}", id);
        }
        return Ok(());
    }
    println!("{}", format!("owbm 目标 {} 的 OpenWrt target:", owbm).cyan());
    for (id, archived, cur) in rows {
        let mark = if cur { " [当前]" } else { "" };
        let arch = if archived { " [有存档]" } else { " [无存档]" };
        println!("  {}{}{}", id.green(), mark.cyan(), arch.yellow());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::owrt::{archive_config, temp_dir_for_test, OwrtTarget};

    #[test]
    fn test_switch_to_missing_archive_backs_up_config() {
        let dir = temp_dir_for_test("switch-backup");
        let src_cfg = dir.join("srcs/immortal/.config");
        std::fs::create_dir_all(src_cfg.parent().unwrap()).unwrap();
        std::fs::write(&src_cfg, "CONFIG_TARGET_mediatek_filogic=y\n").unwrap();
        let t = OwrtTarget { board: "rockchip".into(), subtarget: Some("armv8".into()) };
        let out = switch_to_at(&dir, "immortal", &t, None).unwrap();
        assert!(matches!(out, SwitchOutcome::BackedUp(_)));
        assert!(!src_cfg.exists());
        let baks: Vec<_> = std::fs::read_dir(dir.join("srcs/immortal")).unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().starts_with(".config.bak-"))
            .collect();
        assert_eq!(baks.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
    
    #[test]
    fn test_switch_dirty_without_decision_errors() {
        let dir = temp_dir_for_test("switch-dirty");
        let src_cfg = dir.join("srcs/immortal/.config");
        std::fs::create_dir_all(src_cfg.parent().unwrap()).unwrap();
        std::fs::write(&src_cfg, "edited=y\n").unwrap();
        let t = OwrtTarget { board: "mediatek".into(), subtarget: Some("filogic".into()) };
        let arc = archive_config(&dir.join("targets"), "immortal", &t);
        std::fs::create_dir_all(arc.parent().unwrap()).unwrap();
        std::fs::write(&arc, "archived=y\n").unwrap();
        let err = switch_to_at(&dir, "immortal", &t, None).unwrap_err();
        assert!(err.to_string().contains("未保存"));
        assert_eq!(std::fs::read_to_string(&src_cfg).unwrap(), "edited=y\n");
        let _ = std::fs::remove_dir_all(&dir);
    }
    
    #[test]
    fn test_switch_discard_replaces_config() {
        let dir = temp_dir_for_test("switch-discard");
        let src_cfg = dir.join("srcs/immortal/.config");
        std::fs::create_dir_all(src_cfg.parent().unwrap()).unwrap();
        std::fs::write(&src_cfg, "edited=y\n").unwrap();
        let t = OwrtTarget { board: "mediatek".into(), subtarget: Some("filogic".into()) };
        let arc = archive_config(&dir.join("targets"), "immortal", &t);
        std::fs::create_dir_all(arc.parent().unwrap()).unwrap();
        std::fs::write(&arc, "archived=y\n").unwrap();
        switch_to_at(&dir, "immortal", &t, Some(SwitchDecision::Discard)).unwrap();
        assert_eq!(std::fs::read_to_string(&src_cfg).unwrap(), "archived=y\n");
        let _ = std::fs::remove_dir_all(&dir);
    }
    
    #[test]
    fn test_switch_save_writes_archive_first() {
        let dir = temp_dir_for_test("switch-save");
        let src_cfg = dir.join("srcs/immortal/.config");
        std::fs::create_dir_all(src_cfg.parent().unwrap()).unwrap();
        std::fs::write(&src_cfg, "edited=y\n").unwrap();
        let old = OwrtTarget { board: "mediatek".into(), subtarget: Some("filogic".into()) };
        let new = OwrtTarget { board: "rockchip".into(), subtarget: Some("armv8".into()) };
        let old_arc = archive_config(&dir.join("targets"), "immortal", &old);
        std::fs::create_dir_all(old_arc.parent().unwrap()).unwrap();
        std::fs::write(&old_arc, "archived-old=y\n").unwrap();
        let new_arc = archive_config(&dir.join("targets"), "immortal", &new);
        std::fs::create_dir_all(new_arc.parent().unwrap()).unwrap();
        std::fs::write(&new_arc, "archived-new=y\n").unwrap();
        switch_to_at(&dir, "immortal", &old, Some(SwitchDecision::Discard)).unwrap();
        std::fs::write(&src_cfg, "CONFIG_TARGET_mediatek=y\nCONFIG_TARGET_mediatek_filogic=y\n").unwrap();
        switch_to_at(&dir, "immortal", &new, Some(SwitchDecision::Save)).unwrap();
        assert_eq!(
            std::fs::read_to_string(&old_arc).unwrap(),
            "CONFIG_TARGET_mediatek=y\nCONFIG_TARGET_mediatek_filogic=y\n"
        );
        assert_eq!(std::fs::read_to_string(&src_cfg).unwrap(), "archived-new=y\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

#[test]
fn test_save_uses_config_content_over_state() {
    let dir = temp_dir_for_test("save-mismatch");
    let src_cfg = dir.join("srcs/immortal/.config");
    std::fs::create_dir_all(src_cfg.parent().unwrap()).unwrap();
    std::fs::write(&src_cfg, "CONFIG_TARGET_rockchip=y\nCONFIG_TARGET_rockchip_armv8=y\n").unwrap();
    let known = vec![
        OwrtTarget { board: "mediatek".into(), subtarget: Some("filogic".into()) },
        OwrtTarget { board: "rockchip".into(), subtarget: Some("armv8".into()) },
    ];
    let saved = save_archive_at(&dir, "immortal", &known).unwrap();
    assert_eq!(saved.id(), "rockchip/armv8");
    let arc = archive_config(&dir.join("targets"), "immortal", &saved);
    assert!(arc.exists());
    assert!(!archive_config(&dir.join("targets"), "immortal", &known[0]).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_list_marks_current_and_archived() {
    let dir = temp_dir_for_test("list-marks");
    let known = vec![
        OwrtTarget { board: "mediatek".into(), subtarget: Some("filogic".into()) },
        OwrtTarget { board: "rockchip".into(), subtarget: Some("armv8".into()) },
    ];
    let arc = archive_config(&dir.join("targets"), "immortal", &known[1]);
    std::fs::create_dir_all(arc.parent().unwrap()).unwrap();
    std::fs::write(&arc, "x=y\n").unwrap();
    let rows = list_rows_at(&dir.join("targets"), "immortal", &known, Some(&known[0]));
    assert_eq!(rows[0], ("mediatek/filogic".to_string(), false, true));
    assert_eq!(rows[1], ("rockchip/armv8".to_string(), true, false));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
    fn test_switch_save_uses_config_content_not_state() {
        let dir = temp_dir_for_test("switch-save-content");
        let src_cfg = dir.join("srcs/immortal/.config");
        std::fs::create_dir_all(src_cfg.parent().unwrap()).unwrap();
        std::fs::write(
            dir.join(".config"),
            "CONFIG_TARGET=immortal\nCONFIG_OWRT_TARGET=mediatek/filogic\n",
        )
        .unwrap();
        std::fs::write(&src_cfg, "CONFIG_TARGET_rockchip=y\nCONFIG_TARGET_rockchip_armv8=y\n").unwrap();
        let old = OwrtTarget { board: "mediatek".into(), subtarget: Some("filogic".into()) };
        let new = OwrtTarget { board: "rockchip".into(), subtarget: Some("armv8".into()) };
        let old_arc = archive_config(&dir.join("targets"), "immortal", &old);
        std::fs::create_dir_all(old_arc.parent().unwrap()).unwrap();
        std::fs::write(&old_arc, "archived-old=y\n").unwrap();
        let new_arc = archive_config(&dir.join("targets"), "immortal", &new);
        std::fs::create_dir_all(new_arc.parent().unwrap()).unwrap();
        std::fs::write(&new_arc, "archived-new=y\n").unwrap();

        switch_to_at(&dir, "immortal", &new, Some(SwitchDecision::Save)).unwrap();

        assert_eq!(std::fs::read_to_string(&old_arc).unwrap(), "archived-old=y\n");
        assert_eq!(
            std::fs::read_to_string(&new_arc).unwrap(),
            "CONFIG_TARGET_rockchip=y\nCONFIG_TARGET_rockchip_armv8=y\n"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_switch_no_archive_and_no_config_reports_no_archive() {
        let dir = temp_dir_for_test("switch-noarchive");
        let t = OwrtTarget { board: "rockchip".into(), subtarget: Some("armv8".into()) };
        let out = switch_to_at(&dir, "immortal", &t, None).unwrap();
        assert!(matches!(out, SwitchOutcome::NoArchive));
        let _ = std::fs::remove_dir_all(&dir);
    }

    // OWBM_TEST_APPEND_POINT
}

