# owbm 多 OpenWrt target 支持 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (- [ ]) syntax for tracking.

**Goal:** 让一个 owbm 目标下挂多套 OpenWrt target 配置（各存一份完整 .config、共用同一份源码树），并把 packagelist 改成按 OpenWrt target 独立。

**Architecture:** 新增 owrt.rs 承载「OpenWrt target 类型 / Makefile 扫描 / 存档路径 / 脏检测」，新增 status.rs 承载 status 输出与固件查找；config.rs 增加 CONFIG_OWRT_TARGET 状态读写与首次迁移；targets.rs 增加 switch_to 与 use/save/load/list；packages.rs 把包列表真源从根 .config 的 CONFIG_PACKAGE_* 换成 targets/<owbm>/<board>_<subtarget>/packagelist.txt。存档始终是完整 .config 原样拷贝，不改写内容。

**Tech Stack:** Rust 2024 edition、clap 4、dialoguer 0.11、anyhow、colored、serde/serde_json、nix。不新增依赖。

**Spec:** docs/superpowers/specs/2026-11-30-owbm-multi-owrt-target-design.md

## Global Constraints

- 仓库根：/home/ikun/openwrt（WSL 发行版 openwrt），Rust 源码在 scripts/owbm，产物二进制复制到 /home/ikun/openwrt/owbm。
- 所有命令通过 wsl_run，distro 固定 "openwrt"。
- 根 .config 只允许三行元数据：CONFIG_TARGET、CONFIG_OWRT_TARGET、CONFIG_SRC；不再写 CONFIG_PACKAGE_*。
- 存档是完整 .config，原样拷进拷出，不做 savedefconfig 压缩，不改写内容。
- 目录布局：targets/<owbm>/<board>_<subtarget>/{.config,packagelist.txt}；无 subtarget 时目录名就是 <board>。
- target 标识一律 board/subtarget（如 mediatek/filogic）；目录名把 / 换成 _。
- 不新增 crate 依赖（要求离线可编译）；测试临时目录用 std::env::temp_dir() 手写，不用 tempfile。
- 不修改 srcs/<owbm> 里除 .config 之外的任何文件；不执行真实 make 构建。
- 每个任务结束提交一次，Conventional Commits。

## Review Focus

1. **未保存就切换**：用户刚 menuconfig 完没 save 就切 target。期望：交互式给「保存并切换 / 不保存直接切 / 取消」；非交互 use 默认报错退出，除非 --save 或 --force。Task 6 的 test_switch_dirty_without_decision_errors 覆盖。
2. **切到无存档 target**：旧 .config 必须改名成 .config.bak-<旧target>-<时间>，不能留在原地冒充新 target 的配置。Task 6 的 test_switch_to_missing_archive_backs_up_config 覆盖。
3. **save 时内容与状态不一致**：.config 里是 rockchip/armv8，状态写着 mediatek/filogic。期望：按 .config 内容存到 rockchip_armv8 并把状态改成它，绝不按状态名存。Task 7 的 test_save_uses_config_content_over_state 覆盖。
4. **无 subtarget 的板子**：armsr / octeon / starfive 这类没有 SUBTARGETS。期望目录名就是 board、bin 路径少一层，不能拼出 armsr_armsr 或 armsr/armsr。Task 1、Task 2、Task 10 的 test_dir_name_without_subtarget / test_scan_board_without_subtarget / test_firmware_path_without_subtarget 覆盖。
5. **固件查找**：mediatek/filogic 的产物是 .itb 不是 .bin，且不能跨 target 找。期望认 sysupgrade.bin/.itb/.img.gz/-efi.img.gz 四类，只在当前 owbm+OpenWrt target 的目录下按 mtime 取最新。Task 10 的 test_find_firmware_itb 与 test_find_firmware_ignores_other_subtarget 覆盖。

## File Structure

- 新建 scripts/src/owrt.rs —— OwrtTarget、Makefile 扫描、.config 识别、存档路径、sha256 脏检测（纯函数，全部可单测）
- 新建 scripts/src/status.rs —— status 三种输出格式 + find_firmware
- 修改 scripts/src/main.rs —— 注册两个新模块
- 修改 scripts/src/app.rs —— 常量 CONFIG_OWRT_TARGET_KEY、CLI 子命令 status 与 target use/save/load/list
- 修改 scripts/src/config.rs —— 状态读写、strip_package_entries、migrate_owrt_state；删除 sync_package_config
- 修改 scripts/src/targets.rs —— SwitchDecision、switch_to、target_use/save/load/list、target_init 调整
- 修改 scripts/src/packages.rs —— read_packagelist/append_packagelist/current_packagelist_path、package_install 改数据源、sync_check
- 修改 owd —— cur_target/src_dir/固件查找改为 eval owbm status --format=shell
- 修改 scripts/completion.bash —— 补 status/use/save/load

---

### Task 1: OwrtTarget 类型与路径映射

**Files:**
- Create: scripts/src/owrt.rs
- Modify: scripts/src/main.rs:1-9（加 mod owrt;）
- Test: scripts/src/owrt.rs 内 #[cfg(test)]

**Interfaces:**
- Produces: OwrtTarget { board: String, subtarget: Option<String> }；id() -> String；dir_name() -> String；bin_rel_path() -> String；parse(&str) -> Result<OwrtTarget>；resolve(&str, &[OwrtTarget]) -> Result<OwrtTarget>；temp_dir_for_test(tag: &str) -> PathBuf

- [ ] **Step 1: 写失败测试**

~~~rust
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
~~~

- [ ] **Step 2: 跑测试确认失败**

Run: cd /home/ikun/openwrt/scripts/owbm && cargo test owrt:: 2>&1 | tail -20
Expected: 编译失败，error[E0433] 找不到 owrt 模块 / OwrtTarget 未定义

- [ ] **Step 3: 实现**

在 scripts/src/owrt.rs 写：struct OwrtTarget 派生 Debug, Clone, PartialEq, Eq；id() 在有 subtarget 时返回 format!("{}/{}", board, subtarget) 否则 board.clone()；dir_name() 在有 subtarget 时 format!("{}_{}", board, subtarget) 否则 board.clone()；bin_rel_path() 与 id() 相同；parse 用 s.split('/')，两段时 board/subtarget、一段时 board、超过两段报错；resolve 先精确匹配 known 里的 id() 或 dir_name()，匹配不到则退回 parse 并校验结果在 known 里，否则 bail 带可用列表。main.rs 顶部加 mod owrt;。

- [ ] **Step 4: 跑测试确认通过**

Run: cd /home/ikun/openwrt/scripts/owbm && cargo test owrt:: 2>&1 | tail -20
Expected: test result: ok. 4 passed

- [ ] **Step 5: 提交**

~~~bash
cd /home/ikun/openwrt && git add scripts/owbm/src/owrt.rs scripts/owbm/src/main.rs
git commit -m "feat(owbm): 新增 OwrtTarget 类型与 board/subtarget 路径映射"
~~~

---

### Task 2: 扫描 target/linux/*/Makefile

**Files:**
- Modify: scripts/src/owrt.rs
- Test: scripts/src/owrt.rs 内 #[cfg(test)]

**Interfaces:**
- Consumes: OwrtTarget（Task 1）
- Produces: scan_owrt_targets(src_dir: &Path) -> Result<Vec<OwrtTarget>>（按 id 字典序排序）；parse_board_makefile(content: &str) -> (Option<String>, Vec<String>)

- [ ] **Step 1: 写失败测试**

~~~rust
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
~~~

- [ ] **Step 2: 跑测试确认失败**

Run: cd /home/ikun/openwrt/scripts/owbm && cargo test owrt:: 2>&1 | tail -20
Expected: 编译失败，scan_owrt_targets 与 parse_board_makefile 未定义

- [ ] **Step 3: 实现**

parse_board_makefile 逐行 trim，行首是 BOARD:= 或 BOARD = 时取等号后 trim 作 board；行首是 SUBTARGETS:= 或 SUBTARGETS = 时把等号后按空白切分（tegra 的 SUBTARGETS := generic 这种带空格写法也要匹配）。scan_owrt_targets 遍历 src_dir/target/linux 下的子目录，读 Makefile（缺失或解析不出 BOARD 则 eprintln 警告并跳过），SUBTARGETS 为空则产出单个 OwrtTarget，否则每个 subtarget 一个；结果按 id() 排序。src_dir/target/linux 不存在时报错「不是 OpenWrt 源码树」。

- [ ] **Step 4: 跑测试确认通过**

Run: cd /home/ikun/openwrt/scripts/owbm && cargo test owrt:: 2>&1 | tail -20
Expected: test result: ok. 8 passed

- [ ] **Step 5: 对真实源码树冒烟（只读）**

Run: cd /home/ikun/openwrt/scripts/owbm && cargo test 2>&1 | tail -5
Expected: 全绿；另手工确认能扫出 immortal 源码里的 mediatek/filogic 与 rockchip/armv8

- [ ] **Step 6: 提交**

~~~bash
cd /home/ikun/openwrt && git add scripts/owbm/src/owrt.rs
git commit -m "feat(owbm): 扫描 target/linux/*/Makefile 得到 OpenWrt target 列表"
~~~

---

### Task 3: 从 OpenWrt .config 识别 target

**Files:**
- Modify: scripts/src/owrt.rs
- Test: scripts/src/owrt.rs 内 #[cfg(test)]

**Interfaces:**
- Consumes: OwrtTarget（Task 1）
- Produces: detect_from_config(config_path: &Path, known: &[OwrtTarget]) -> Result<Option<OwrtTarget>>

- [ ] **Step 1: 写失败测试**

~~~rust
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
~~~

- [ ] **Step 2: 跑测试确认失败**

Run: cd /home/ikun/openwrt/scripts/owbm && cargo test owrt::detect 2>&1 | tail -20
Expected: 编译失败，detect_from_config 未定义

- [ ] **Step 3: 实现**

文件不存在返回 Ok(None)。否则读全文，对 known 里每个 target 检查是否含 format!("CONFIG_TARGET_{}=y", t.dir_name())（即 mediatek_filogic / armsr）；命中多个时报错要求用户手工 target use；都不命中返回 None。

- [ ] **Step 4: 跑测试确认通过**

Run: cd /home/ikun/openwrt/scripts/owbm && cargo test owrt::detect 2>&1 | tail -20
Expected: test result: ok. 3 passed

- [ ] **Step 5: 提交**

~~~bash
cd /home/ikun/openwrt && git add scripts/owbm/src/owrt.rs
git commit -m "feat(owbm): 从 OpenWrt .config 识别当前 target"
~~~

---

### Task 4: 存档路径与脏检测

**Files:**
- Modify: scripts/src/owrt.rs
- Test: scripts/src/owrt.rs 内 #[cfg(test)]

**Interfaces:**
- Consumes: OwrtTarget（Task 1）
- Produces: archive_dir(targets_dir, owbm, t) -> PathBuf；archive_config(...) -> PathBuf；archive_packagelist(...) -> PathBuf；sha256_file(path) -> Result<Option<String>>；is_dirty(src_config: &Path, archive_config: &Path) -> Result<bool>

- [ ] **Step 1: 写失败测试**

~~~rust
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
~~~

- [ ] **Step 2: 跑测试确认失败**

Run: cd /home/ikun/openwrt/scripts/owbm && cargo test owrt:: 2>&1 | tail -20
Expected: 编译失败，archive_config / is_dirty 未定义

- [ ] **Step 3: 实现**

archive_dir = targets_dir/<owbm>/<t.dir_name()>；三个函数在其上拼 .config / packagelist.txt。sha256_file 用 std::fs::read + 自己实现 SHA-256（不引依赖：写一个约 40 行的纯函数 sha256_hex(&[u8]) -> String，带标准测试向量 "abc" -> ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad）；文件不存在返回 Ok(None)。is_dirty：两边任一缺失返回 true，否则比较 sha256。

- [ ] **Step 4: 跑测试确认通过**

Run: cd /home/ikun/openwrt/scripts/owbm && cargo test owrt:: 2>&1 | tail -20
Expected: test result: ok. 15 passed

- [ ] **Step 5: 提交**

~~~bash
cd /home/ikun/openwrt && git add scripts/owbm/src/owrt.rs
git commit -m "feat(owbm): 存档路径与 sha256 脏检测"
~~~

---

### Task 5: 根 .config 状态读写与首次迁移

**Files:**
- Modify: scripts/src/app.rs:7-13（加 CONFIG_OWRT_TARGET_KEY）
- Modify: scripts/src/config.rs（加 get/set/strip/migrate；删 sync_package_config）
- Test: scripts/src/config.rs 内 #[cfg(test)]

**Interfaces:**
- Consumes: OwrtTarget、detect_from_config、archive_packagelist（Task 1-4）
- Produces: CONFIG_OWRT_TARGET_KEY = "CONFIG_OWRT_TARGET"；get_current_owrt_target() -> Result<Option<OwrtTarget>>；set_current_owrt_target(&OwrtTarget) -> Result<()>；strip_package_entries(&Path) -> Result<usize>；migrate_owrt_state(&Path, &str, &[OwrtTarget]) -> Result<MigrationReport>；struct MigrationReport { detected: Option<OwrtTarget>, seeded_packagelist: bool, stripped: usize, legacy_config: Option<PathBuf> }

- [ ] **Step 1: 写失败测试**

~~~rust
#[test]
fn test_set_and_get_owrt_target() {
    let dir = temp_dir_for_test("state-rw");
    let cfg = dir.join(".config");
    std::fs::write(&cfg, "CONFIG_TARGET=immortal\nCONFIG_SRC=u;r\n").unwrap();
    set_owrt_target_in(&cfg, &OwrtTarget { board: "mediatek".into(), subtarget: Some("filogic".into()) }).unwrap();
    let got = read_owrt_target_from(&cfg).unwrap().unwrap();
    assert_eq!(got.id(), "mediatek/filogic");
    let text = std::fs::read_to_string(&cfg).unwrap();
    assert!(text.contains("CONFIG_OWRT_TARGET=mediatek/filogic"));
    assert!(text.contains("CONFIG_TARGET=immortal"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_migrate_reports_legacy_config_without_moving_it() {
    let dir = temp_dir_for_test("migrate-legacy");
    std::fs::create_dir_all(dir.join("targets/immortal")).unwrap();
    let legacy = dir.join("targets/immortal/.config");
    std::fs::write(&legacy, "CONFIG_TARGET_mediatek=y\n").unwrap();
    std::fs::write(dir.join(".config"), "CONFIG_TARGET=immortal\n").unwrap();
    let known = vec![OwrtTarget { board: "mediatek".into(), subtarget: Some("filogic".into()) }];
    let report = migrate_owrt_state(&dir, "immortal", &known).unwrap();
    assert_eq!(report.legacy_config.as_deref(), Some(legacy.as_path()));
    assert!(legacy.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_strip_package_entries() {
    let dir = temp_dir_for_test("strip-pkg");
    let cfg = dir.join(".config");
    std::fs::write(&cfg, "CONFIG_TARGET=immortal\nCONFIG_PACKAGE_mwan3=y\nCONFIG_OWRT_TARGET=armsr\n").unwrap();
    let removed = strip_package_entries(&cfg).unwrap();
    assert_eq!(removed, 1);
    let text = std::fs::read_to_string(&cfg).unwrap();
    assert!(!text.contains("CONFIG_PACKAGE_"));
    assert!(text.contains("CONFIG_OWRT_TARGET=armsr"));
    let _ = std::fs::remove_dir_all(&dir);
}
~~~

- [ ] **Step 2: 跑测试确认失败**

Run: cd /home/ikun/openwrt/scripts/owbm && cargo test config:: 2>&1 | tail -20
Expected: 编译失败，set_owrt_target_in / strip_package_entries 未定义

- [ ] **Step 3: 实现**

config.rs 内新增按显式路径工作的内部函数 read_owrt_target_from(&Path) / set_owrt_target_in(&Path, &OwrtTarget)（复用现有 update_config 的行改写逻辑，但接受路径参数，避免依赖 current_dir），以及对外包装 get_current_owrt_target / set_current_owrt_target（用 current_dir 的 .config）。strip_package_entries 删除所有以 CONFIG_PACKAGE_ 开头的行并返回条数。migrate_owrt_state：若已有 CONFIG_OWRT_TARGET 则 detected=None、不做任何事；否则调 detect_from_config 推断，命中则写状态并把 targets/<owbm>/packagelist.txt 复制到 archive_packagelist（目标已存在则不覆盖，seeded_packagelist=true）；最后 strip_package_entries。app.rs 加常量 CONFIG_OWRT_TARGET_KEY。同时删除 sync_package_config 及其在 targets.rs / app.rs 的调用点（改成 Task 7 的新逻辑，本任务先留 TODO 编译占位：调用点临时改为 migrate_owrt_state）。

- [ ] **Step 3b: 迁移时报告旧位置存档**

migrate_owrt_state 里：若 targets/<owbm>/.config 存在，把路径填进 report.legacy_config，并打印一行「targets/<owbm>/.config 在旧位置未收编，如需使用请手工 cp 到 targets/<owbm>/<board>_<subtarget>/.config」。不移动、不复制该文件。

- [ ] **Step 4: 跑测试确认通过**

Run: cd /home/ikun/openwrt/scripts/owbm && cargo test config:: 2>&1 | tail -20
Expected: test result: ok. 2 passed；cargo build 无错误

- [ ] **Step 5: 提交**

~~~bash
cd /home/ikun/openwrt && git add scripts/owbm/src/app.rs scripts/owbm/src/config.rs scripts/owbm/src/targets.rs
git commit -m "feat(owbm): 根 .config 增加 CONFIG_OWRT_TARGET 状态与首次迁移"
~~~

---

### Task 6: 切换核心 switch_to

**Files:**
- Modify: scripts/src/targets.rs
- Test: scripts/src/targets.rs 内 #[cfg(test)]

**Interfaces:**
- Consumes: OwrtTarget、archive_config、is_dirty（Task 1-4）、set/get_current_owrt_target（Task 5）
- Produces: enum SwitchDecision { Save, Discard, Cancel }；switch_to_at(project_root: &Path, owbm: &str, target: &OwrtTarget, decision: Option<SwitchDecision>) -> Result<SwitchOutcome>；enum SwitchOutcome { Switched, BackedUp(PathBuf), Cancelled }

- [ ] **Step 1: 写失败测试**

~~~rust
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
    std::fs::write(&src_cfg, "edited=y\n").unwrap();
    switch_to_at(&dir, "immortal", &new, Some(SwitchDecision::Save)).unwrap();
    assert_eq!(std::fs::read_to_string(&old_arc).unwrap(), "edited=y\n");
    assert_eq!(std::fs::read_to_string(&src_cfg).unwrap(), "archived-new=y\n");
    let _ = std::fs::remove_dir_all(&dir);
}
~~~

- [ ] **Step 2: 跑测试确认失败**

Run: cd /home/ikun/openwrt/scripts/owbm && cargo test targets:: 2>&1 | tail -20
Expected: 编译失败，switch_to_at / SwitchOutcome 未定义

- [ ] **Step 3: 实现**

switch_to_at 流程：读状态里的旧 target（get 用显式路径版本）；算 srcs/<owbm>/.config 与旧存档；若旧 target 存在且 is_dirty 为真——decision 为 None 则 bail「当前 .config 未保存（与 <旧target> 的存档不一致），请用 --save 保存或 --force 放弃」；Save 则先把 .config 拷进旧存档目录（目录不存在则创建）；Cancel 返回 Cancelled。然后看新 target 存档是否存在：存在则拷进 srcs/<owbm>/.config，返回 Switched；不存在则若 srcs/<owbm>/.config 存在就 rename 成 .config.bak-<旧target dir_name 或 unknown>-<YYYYmmdd-HHMMSS>，返回 BackedUp(该路径)。最后写状态 CONFIG_OWRT_TARGET。文件名时间用 chrono 不可用，改用 std::time::SystemTime 转秒数拼成 epoch 秒（或按本地时间用 libc？不引依赖：用 epoch 秒）。

- [ ] **Step 4: 跑测试确认通过**

Run: cd /home/ikun/openwrt/scripts/owbm && cargo test targets:: 2>&1 | tail -20
Expected: test result: ok. 4 passed

- [ ] **Step 5: 提交**

~~~bash
cd /home/ikun/openwrt && git add scripts/owbm/src/targets.rs
git commit -m "feat(owbm): 切换 OpenWrt target 的核心逻辑与脏检查"
~~~

---

### Task 7: 命令接入 use / save / load / list 与两级 select

**Files:**
- Modify: scripts/src/app.rs（TargetAction 加 Use/Save/Load/List，Status 子命令）
- Modify: scripts/src/targets.rs（target_use / target_save / target_load / target_list）
- Modify: scripts/src/config.rs（change_target 改两级）
- Modify: scripts/src/build.rs（build 前脏警告）
- Test: scripts/src/targets.rs 内 #[cfg(test)]

**Interfaces:**
- Consumes: switch_to_at、SwitchDecision（Task 6）、scan_owrt_targets、archive_*（Task 2-4）、set_current_owrt_target（Task 5）
- Produces: target_use(input: &str, save: bool, force: bool) -> Result<()>；target_save() -> Result<()>；target_load(input: Option<&str>) -> Result<()>；target_list(plain: bool) -> Result<()>

- [ ] **Step 1: 写失败测试**

~~~rust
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
    let saved = save_archive_at(&dir, "immortal", &known, &OwrtTarget { board: "mediatek".into(), subtarget: Some("filogic".into()) }).unwrap();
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
~~~

- [ ] **Step 2: 跑测试确认失败**

Run: cd /home/ikun/openwrt/scripts/owbm && cargo test targets:: 2>&1 | tail -20
Expected: 编译失败，save_archive_at / list_rows_at 未定义

- [ ] **Step 3: 实现**

save_archive_at(project_root, owbm, known, current_state)：读 srcs/<owbm>/.config，用 detect_from_config 得到真实 target（失败则 bail「.config 里识别不出唯一 target」），把它拷进 archive_config 并 set 状态为该 target，返回它。list_rows_at(targets_dir, owbm, known, current) 返回 Vec<(String id, bool 有存档, bool 是当前)>。target_use：扫 srcs/<owbm> 得 known，resolve 输入，switch_to_at 的 decision 由 --save/--force 映射（都没有则 None）。target_load：读存档（input 为空用当前状态），拷进 srcs/<owbm>/.config，脏则同样走 decision。target_list：打印 id、[当前]、[有存档]/[无存档]；plain 模式只打 id。change_target：第一级选 owbm 目标（沿用现有 dialoguer Select），第二级选 OpenWrt target（用 list_rows_at 的标记做提示），选定后调 switch_to_at，decision 由 dialoguer 三选一产生。app.rs 接子命令。

- [ ] **Step 3b: target_init 与 build 前脏警告**

target_init：克隆完成后，若 CONFIG_OWRT_TARGET 已选且该 target 有存档，把存档拷进 srcs/<owbm>/.config 并打印；若 targets/<owbm>/packagelist.txt 存在而该 target 目录还没有 packagelist.txt，则复制过去；删除原先对 sync_package_config 的调用。build.rs 的 build()：调 run_make 前用 is_dirty 判断，脏则 eprintln 一行「警告：当前 .config 与 <target> 的存档不一致，本次编译用的不是存档版本」，不中断。

- [ ] **Step 4: 跑测试确认通过**

Run: cd /home/ikun/openwrt/scripts/owbm && cargo test 2>&1 | tail -10
Expected: 全绿

- [ ] **Step 5: 手工冒烟（不动 srcs 的 .config）**

Run: cd /home/ikun/openwrt && ./owbm target list 2>/dev/null || echo "需先完成 Task 12 部署"
Expected: 未部署时走 Task 12；本步骤只确认 cargo run -- target list 能列出 mediatek/filogic 与 rockchip/armv8

- [ ] **Step 6: 提交**

~~~bash
cd /home/ikun/openwrt && git add scripts/owbm/src/app.rs scripts/owbm/src/config.rs scripts/owbm/src/targets.rs
git commit -m "feat(owbm): target use/save/load/list 与两级 select"
~~~

---

### Task 8: packagelist 真源迁移

**Files:**
- Modify: scripts/src/packages.rs:435-530（package_install 改数据源）
- Modify: scripts/src/packages.rs（加 read/append/current_path）
- Test: scripts/src/packages.rs 内 #[cfg(test)]

**Interfaces:**
- Consumes: current_packagelist_path（本任务）、archive_packagelist（Task 4）
- Produces: read_packagelist(&Path) -> Result<Vec<String>>；append_packagelist(&Path, &[String]) -> Result<usize>；current_packagelist_path() -> Result<PathBuf>

- [ ] **Step 1: 写失败测试**

~~~rust
#[test]
fn test_read_packagelist_skips_comments_and_blanks() {
    let dir = temp_dir_for_test("pl-read");
    let p = dir.join("packagelist.txt");
    std::fs::write(&p, "# note\nmwan3\n\nluci-app-mwan3\n").unwrap();
    assert_eq!(read_packagelist(&p).unwrap(), vec!["mwan3".to_string(), "luci-app-mwan3".to_string()]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_append_packagelist_dedupes() {
    let dir = temp_dir_for_test("pl-append");
    let p = dir.join("packagelist.txt");
    std::fs::write(&p, "mwan3\n").unwrap();
    let added = append_packagelist(&p, &["mwan3".to_string(), "openclash".to_string()]).unwrap();
    assert_eq!(added, 1);
    let text = std::fs::read_to_string(&p).unwrap();
    assert_eq!(text.matches("mwan3").count(), 1);
    assert!(text.contains("openclash"));
    let _ = std::fs::remove_dir_all(&dir);
}
~~~

- [ ] **Step 2: 跑测试确认失败**

Run: cd /home/ikun/openwrt/scripts/owbm && cargo test packages:: 2>&1 | tail -20
Expected: 编译失败，read_packagelist 未定义

- [ ] **Step 3: 实现**

read_packagelist 逐行 trim，跳过空行与 # 开头；append_packagelist 读现有集合，只追加不在其中的，返回追加条数，保持原文件内容顺序并在末尾补行。current_packagelist_path 由 CONFIG_TARGET + CONFIG_OWRT_TARGET 拼出 archive_packagelist；任一缺失则 bail「请先 owbm select 选择目标与 OpenWrt target」。package_install 改为读 current_packagelist_path 而不是根 .config 的 CONFIG_PACKAGE_*；requested 非空时先 append 进该 packagelist 再按它安装。

- [ ] **Step 4: 跑测试确认通过**

Run: cd /home/ikun/openwrt/scripts/owbm && cargo test packages:: 2>&1 | tail -20
Expected: test result: ok. 2 passed

- [ ] **Step 5: 提交**

~~~bash
cd /home/ikun/openwrt && git add scripts/owbm/src/packages.rs
git commit -m "feat(owbm): packagelist 改为按 OpenWrt target 独立的唯一真源"
~~~

---

### Task 9: sync 校验与退出码

**Files:**
- Modify: scripts/src/packages.rs（加 sync_check）
- Modify: scripts/src/app.rs（Command::Sync 走新实现）
- Test: scripts/src/packages.rs 内 #[cfg(test)]

**Interfaces:**
- Consumes: read_packagelist（Task 8）、find_package_dir（现有）
- Produces: sync_check(project_root: &Path, packagelist: &Path) -> Result<Vec<String>>（返回缺失条目）

- [ ] **Step 1: 写失败测试**

~~~rust
#[test]
fn test_sync_check_reports_missing() {
    let dir = temp_dir_for_test("sync-missing");
    let pl = dir.join("packagelist.txt");
    std::fs::write(&pl, "definitely-not-a-real-package-xyz\n").unwrap();
    let missing = sync_check(&dir, &pl).unwrap();
    assert_eq!(missing, vec!["definitely-not-a-real-package-xyz".to_string()]);
    let _ = std::fs::remove_dir_all(&dir);
}
~~~

- [ ] **Step 2: 跑测试确认失败**

Run: cd /home/ikun/openwrt/scripts/owbm && cargo test packages::sync 2>&1 | tail -20
Expected: 编译失败，sync_check 未定义

- [ ] **Step 3: 实现**

sync_check 对 read_packagelist 的每条调 find_package_dir（在 project_root/packages 与 srcs/<owbm>/package 下找），找不到就收集。app.rs 的 Command::Sync 改为：打印缺失清单，非空时 process::exit(1)，不写任何文件。

- [ ] **Step 4: 跑测试确认通过**

Run: cd /home/ikun/openwrt/scripts/owbm && cargo test packages::sync 2>&1 | tail -20
Expected: test result: ok. 1 passed

- [ ] **Step 5: 提交**

~~~bash
cd /home/ikun/openwrt && git add scripts/owbm/src/packages.rs scripts/owbm/src/app.rs
git commit -m "feat(owbm): sync 改为校验 packagelist 存在性并以退出码报告"
~~~

---

### Task 10: status 三格式与固件查找

**Files:**
- Create: scripts/src/status.rs
- Modify: scripts/src/main.rs（加 mod status;）
- Modify: scripts/src/app.rs（Command::Status(StatusArgs)）
- Test: scripts/src/status.rs 内 #[cfg(test)]

**Interfaces:**
- Consumes: OwrtTarget、archive_config、is_dirty（Task 1-4）、get_current_*（Task 5）
- Produces: enum StatusFormat { Human, Shell, Json }；find_firmware(src_dir: &Path, t: &OwrtTarget) -> Option<PathBuf>；status(fmt: StatusFormat) -> Result<()>；status_fields_at(project_root: &Path) -> Result<Vec<(String, String)>>

- [ ] **Step 1: 写失败测试**

~~~rust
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
~~~

- [ ] **Step 2: 跑测试确认失败**

Run: cd /home/ikun/openwrt/scripts/owbm && cargo test status:: 2>&1 | tail -20
Expected: 编译失败，status 模块不存在

- [ ] **Step 3: 实现**

find_firmware 只在 src_dir/bin/targets/<t.bin_rel_path()> 下找，候选后缀 ["-sysupgrade.bin", "-sysupgrade.itb", "-sysupgrade.img.gz", "-efi.img.gz"]，取 mtime 最新的一个；目录不存在返回 None。status_fields_at 产出键值对：owbm_target、owrt_target、src_dir、src_config、archive_config、dirty（true/false）、firmware、firmware_time。status() 按格式输出：Human 用 colored 排版，Shell 每行 KEY=VALUE 且键名 OWBM_TARGET / OWRT_TARGET / SRC_DIR / SRC_CONFIG / ARCHIVE_CONFIG / DIRTY / FIRMWARE，Json 用 serde_json::json! 输出同名字段。app.rs 加 status 子命令与 --format 参数（human|shell|json，默认 human）。

- [ ] **Step 4: 跑测试确认通过**

Run: cd /home/ikun/openwrt/scripts/owbm && cargo test 2>&1 | tail -10
Expected: 全绿

- [ ] **Step 5: 提交**

~~~bash
cd /home/ikun/openwrt && git add scripts/owbm/src/status.rs scripts/owbm/src/main.rs scripts/owbm/src/app.rs
git commit -m "feat(owbm): status 三格式输出与固件查找"
~~~

---

### Task 11: owd 与 bash 补全

**Files:**
- Modify: owd:14-25（cur_target/src_dir 改走 owbm status）
- Modify: owd:59（固件查找改用 status 的 FIRMWARE）
- Modify: scripts/completion.bash:10-16

**Interfaces:**
- Consumes: owbm status --format=shell（Task 10）

- [ ] **Step 1: 改 owd**

把 cur_target() 与 src_dir() 合并为 owbm_state()：eval "$("$ROOT/owbm" status --format=shell 2>/dev/null)" 后使用 OWBM_TARGET / OWRT_TARGET / SRC_DIR；owbm 不存在或返回非零时 die 并提示先编译。src_dir 仍要求目录存在。owd status 的固件行改用 FIRMWARE 与 FIRMWARE_TIME（为空则显示「无固件」）。

- [ ] **Step 2: 改补全**

case $prev 里 owbm 一级子命令加 status；target 二级加 use save load list；target use 的参数用 "$ROOT/owbm" target list --plain 的输出补全（失败则留空）。

- [ ] **Step 3: 语法检查**

Run: bash -n /home/ikun/openwrt/owd && bash -n /home/ikun/openwrt/scripts/completion.bash
Expected: 无输出、退出码 0

- [ ] **Step 4: 提交**

~~~bash
cd /home/ikun/openwrt && git add owd scripts/completion.bash
git commit -m "feat(owbm): owd 改用 owbm status 取状态，补全新增子命令"
~~~

---

### Task 12: 编译、冒烟验证与部署

**Files:**
- 无代码改动（可能修 bug）

**Interfaces:**
- Consumes: 全部前置任务

- [ ] **Step 1: 备份正在用的配置**

Run: cp /home/ikun/openwrt/srcs/immortal/.config /tmp/owbm-smoke-before.config && sha256sum /tmp/owbm-smoke-before.config
Expected: 记录 sha256

- [ ] **Step 2: 编译**

Run: cd /home/ikun/openwrt && bash scripts/build.sh release 2>&1 | tail -5
Expected: 编译通过，已编译并复制：... -> /home/ikun/openwrt/owbm

- [ ] **Step 3: 单元测试全绿**

Run: cd /home/ikun/openwrt/scripts/owbm && cargo test 2>&1 | tail -5
Expected: 所有 test result: ok

- [ ] **Step 4: 命令冒烟**

Run: cd /home/ikun/openwrt && ./owbm list && ./owbm status && ./owbm status --format=json && ./owbm target list
Expected: 四条都成功；target list 列出 mediatek/filogic 与 rockchip/armv8，mediatek/filogic 标 [有存档]（Task 5 迁移已收编）或 [无存档] 并给出提示

- [ ] **Step 5: 切换冒烟（会改 .config，已备份）**

Run: cd /home/ikun/openwrt && ./owbm target save && ./owbm target use rockchip/armv8 --force && ./owbm status | grep -i owrt && ./owbm target use mediatek/filogic --force
Expected: 两次切换都成功，status 的 OpenWrt target 跟着变；srcs/immortal/.config 在切到 rockchip/armv8 时被备份成 .config.bak-*

- [ ] **Step 6: 还原并核对**

Run: cp /tmp/owbm-smoke-before.config /home/ikun/openwrt/srcs/immortal/.config && sha256sum /home/ikun/openwrt/srcs/immortal/.config
Expected: sha256 与 Step 1 一致

- [ ] **Step 7: 提交**

~~~bash
cd /home/ikun/openwrt && git status -sb && git log --oneline -3
git commit -am "chore(owbm): 冒烟验证后同步工作区" || true
~~~

---

## 执行说明

- 每个任务独立可测、独立提交；不要跨任务合并提交。
- 任一任务失败时不要跳过后面的任务，先修当前任务。
- Task 12 的 Step 5 会真实改写 srcs/immortal/.config，Step 1 与 Step 6 是它的保险，缺一不可。
- 回退快照：/mnt/b/custom/owbm-rollback-20261130-231354/

## 评审修复轮（2026-11-30 深夜）

评审提出 1 Critical + 8 Important + 10 Minor，已按「先写失败测试再修」处理：

- C1 切换路径的「保存并切换」按状态名存档 → 改为按 .config 内容识别（detect_from_config_anywhere），新增测试 test_switch_save_uses_config_content_not_state。
- I1 扫描器漏掉目录派生的 subtarget（armsr/octeon/starfive）→ 补 board/*/target.mk 回退，测试 test_scan_derives_subtargets_from_target_mk。
- I2 target list 有写副作用、--plain 被提示污染 → 改为只读。
- I3 迁移删 CONFIG_PACKAGE_* 无备份 → 先备份 .config.owbm-migrate-时间戳，测试 test_migrate_backs_up_root_config_before_strip。
- I4 无存档且无 .config 时谎报「已载入存档」→ 新增 SwitchOutcome::NoArchive 与文案，测试 test_switch_no_archive_and_no_config_reports_no_archive。
- I5 切 owbm 目标后 CONFIG_OWRT_TARGET 不重算 → 变更时清空并重新识别。
- I6 切换非原子 → 失败时回滚源码树 .config。
- I7 死代码 → 删除 config_sync、set_current_owrt_target，cargo build 0 warning。
- I8 测试缺口 → 见 C1 的新测试。
- Minor：备份名改用 YYYYmmdd-HHMMSS（冲突再补纳秒）、save_archive_at 去掉无用参数、--format 非法值报错、--save 与 --force 冲突报错、status human 格式把固件时间转成 UTC、find_firmware 同 mtime 时按文件名定序、package_install 过时文案、补全支持 load。
