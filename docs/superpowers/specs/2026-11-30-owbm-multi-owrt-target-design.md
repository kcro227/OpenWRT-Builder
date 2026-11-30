# owbm 多 OpenWrt target 支持 设计文档

日期：2026-11-30
状态：待审批
仓库：~/openwrt（kcro227/OpenWRT-Builder，分支 rust）

## 意图与为什么

现在 owbm 的一个「目标」= 一份源码树 + 一套包列表 + 一套 OpenWrt 配置，但 OpenWrt 自己的 .config 一直躺在 srcs/<owbm>/.config 里没人管。同一份 immortalwrt 源码既能编 mediatek/filogic 也能编 rockchip/armv8，为了两个芯片就得复制两整份源码树——磁盘和下载都浪费。

这次要的是：**一个 owbm 目标下面挂多个 OpenWrt target，各存一份 .config，共用同一份源码树**。切换 OpenWrt target 时把对应存档拷进源码树，并且绝不静默丢配置。

## 目标

- 同一个 owbm 目标（如 immortal）下可以有多套 OpenWrt target 配置（mediatek/filogic、rockchip/armv8……），共用 srcs/immortal 这一份源码。
- OpenWrt target 列表从源码自动扫描得出，不靠手工维护清单。
- 每套配置的完整 .config 存档在 targets/<owbm>/<board>_<subtarget>/.config。
- .config 只在显式 save 时写入存档；切换前检测「未保存」，给出保存 / 直接切 / 取消三选一。
- 包列表（packagelist.txt）按 OpenWrt target 独立。
- owbm 提供机器可读的 status 输出，owd 改为调用它，不再自己解析 .config。

## 非目标

- 不做并行构建调度，不在一次 make 里出多个 target 的镜像（OpenWrt 本身不支持）。
- 不自动 make clean / dirclean；切换 target 后的重编交给 make 自己。
- 不改 OpenWrt 源码、不动 feeds 内容、不改 srcs/<owbm> 里除 .config 之外的任何文件。
- 不重写现有的 export/import、target add/remove、custom 脚本机制。
- 不把 resource/ 和 custom/ 按 OpenWrt target 拆分（它们仍属于 owbm 目标）。

## 反目标（即使技术上跑通也算失败）

- 切换 target 时静默覆盖或丢弃用户刚在 menuconfig 里改的 .config。
- 把 A target 的配置存成 B target 的名字。
- 切完之后 owd 找不到固件，或者拿到别的 target 的固件。

## 约束

- 状态文件是项目根 .config，只保留三行元数据：CONFIG_TARGET、CONFIG_OWRT_TARGET、CONFIG_SRC。不再写 CONFIG_PACKAGE_*。
- 存档是完整 .config（约 336KB），不做 defconfig 压缩。
- 目录布局：targets/<owbm>/<board>_<subtarget>/{.config,packagelist.txt}；无 subtarget 时目录名就是 <board>。
- 目标名统一用 board/subtarget 形式（如 mediatek/filogic），目录名用 board_subtarget。
- 代码改在 ~/openwrt/scripts/owbm，改完 cargo build --release 并复制到 ~/openwrt/owbm。

## 方案

### 方案一：packagelist.txt 当唯一真源（选定）

根 .config 只留三行；包集合的唯一真源是每个 OpenWrt target 目录里的 packagelist.txt。package install 直接读它，sync 退化为校验。

- 好处：状态单一来源，切换 target 时包集合天然跟着走，不会出现「切了 target 但包装的还是上一个的」。
- 代价：老的 CONFIG_PACKAGE_* 状态作废，迁移时忽略（packagelist.txt 里已有同样的包，实际无损失）。
- 选定理由：与「根 .config 只留三行元数据」的决定一致，改动集中在 config.rs 与 packages.rs 两处。

### 方案二：根 .config 里按 target 分段

保留 CONFIG_PACKAGE_*，为每个 OpenWrt target 存一段，切换时激活对应段。

- 好处：沿用现有代码路径。
- 坏处：根 .config 变成多段落状态文件，解析、写入、回滚都变复杂，owd 与补全也要理解分段。
- 未选：复杂度和出错面都更高，收益只是少改两个函数。

### 方案三：只做 target 选择与 save/load，包列表不动

- 未选：会出现「切了 target 但包装的还是上一个 target 的集合」这种错配。

## 数据结构

### 根 .config

    CONFIG_TARGET=immortal
    CONFIG_OWRT_TARGET=mediatek/filogic
    CONFIG_SRC=https://github.com/...;25.12

CONFIG_OWRT_TARGET 缺失 = 还没有选过 OpenWrt target。

### 目录

    targets/immortal/
      source.json
      custom/                     # 不变，属于 owbm 目标
      resource/                   # 不变，属于 owbm 目标
      packagelist.txt             # 种子模板：新 OpenWrt target 目录从这里复制 packagelist
      mediatek_filogic/
        .config
        packagelist.txt
      rockchip_armv8/
        .config
        packagelist.txt

## 命令

| 命令 | 语义 |
| --- | --- |
| owbm select | 两级交互：先选 owbm 目标，再选它的 OpenWrt target；列表标注 [当前] / [有存档] / [无存档]。 |
| owbm target use <board/subtarget> | 非交互切换，给脚本用。 |
| owbm target save | 把 srcs/<owbm>/.config 存进存档目录。 |
| owbm target load [<target>] | 把存档拷进 srcs/<owbm>/.config。 |
| owbm target list | 列出扫描到的 OpenWrt target，标注是否有存档、哪个是当前。 |
| owbm status [--format=human\|shell\|json] | 当前 owbm 目标 / OpenWrt target / 源码路径 / 存档路径 / 是否脏 / 最近固件。 |
| owbm sync | 校验当前 target 的 packagelist 里每个包能否在 packages/ 或源码树里找到，报缺失，不改文件。 |
| owbm package install [包…] | 无参数 = 装当前 target packagelist 全部；带参数 = 装指定包并追加进该 target 的 packagelist。 |
| owbm build / target config·feed·download·clean·distclean / run / custom | 语义不变，仍作用于 srcs/<owbm>。 |

## 行为细则

### 未保存检测

脏 = sha256(srcs/<owbm>/.config) != sha256(targets/<owbm>/<owrt>/.config)；存档不存在也算脏（无存档）。

- select / target use / target load 遇到脏：交互式给「保存并切换 / 不保存直接切 / 取消」；非交互（target use）默认报错退出，除非给 --save 或 --force。
- build 遇到脏：只在 stderr 打一行警告，不拦。

### 切到没有存档的 target

把 srcs/<owbm>/.config 改名成 .config.bak-<旧target>-<YYYYmmdd-HHMMSS>，状态切过去，提示「这个 target 还没有存档，menuconfig 配好后执行 owbm target save」。绝不把上一个 target 的配置当成本 target 的配置留在原地。

### save 时内容与状态不一致

以 .config 内容为准：从 srcs/<owbm>/.config 里解析 CONFIG_TARGET_<board>_<subtarget>=y，存到对应的存档目录，并把 CONFIG_OWRT_TARGET 更新成它。解析不出唯一 target 时报错，不写任何文件。

### OpenWrt target 扫描

读 srcs/<owbm>/target/linux/*/Makefile：

- BOARD:= 或 BOARD = 取板名；SUBTARGETS:= 取子目标列表（可能为空）。
- 有 SUBTARGETS 输出 board/subtarget，无则输出 board。
- Makefile 缺失或解析不出 BOARD 的目录跳过并警告。
- 源码树不存在时报错，提示先 owbm target init。

### 首次运行迁移

- 根 .config 没有 CONFIG_OWRT_TARGET 时，从 srcs/<owbm>/.config 里解析 CONFIG_TARGET_xxx=y 推断出 OpenWrt target，写入状态，并打印提示（只提示，不搬 .config）。
- 若该 target 的存档目录里没有 packagelist.txt，而 targets/<owbm>/packagelist.txt 存在，则复制过去，旧文件保留。
- 根 .config 里遗留的 CONFIG_PACKAGE_* 行在迁移时移除，并提示「包集合已迁移到 targets/<owbm>/<target>/packagelist.txt」。

### owd 与补全

- owd 的 cur_target / src_dir / 固件查找改为 eval "$(owbm status --format=shell)"，使用 OWBM_TARGET / OWRT_TARGET / SRC_DIR / FIRMWARE。
- completion.bash 增加 status / use / save / load，target use 的参数补全来自 owbm target list --plain。

## 验证

- cd scripts/owbm && cargo build --release 通过，无新增 warning 报错。
- 冒烟：owbm list、owbm status、owbm status --format=json、owbm target list、owbm target use 切到另一个 target 再切回、owbm target save、故意改 .config 触发脏检测三选一。
- bash -n owd 与 bash -n scripts/completion.bash 通过。
- 不跑任何真实 make 构建，不动 srcs 里的 build_dir/bin。

## 留给实现者的选择

- 新模块名与文件划分（建议新增 scripts/src/owrt.rs，扫描 + 存档 + 脏检测放这里）。
- status 的具体字段集合与 shell 变量名。
- 交互文案与颜色。
- 备份文件名的具体格式。

## 评审后的补充决议（2026-11-30）

评审提出 7 点，2 点由用户决定，5 点由实现方拍板。以下决议优先于上文冲突处。

### 用户决定

1. **packagelist 的语义 = 只表示「要 vendor 进源码树」**。它决定把 packages/ 里哪些包目录复制进 srcs/<owbm>/package/custom，不决定 OpenWrt 构建里是否启用（那由该 target 的 .config 决定）。
   - 切换 target 不清理上一个 target 装进 package/custom 的残留；没启用的包不影响构建。
   - owbm sync 只校验 packagelist 每个条目能否在 packages/ 或源码树里找到，缺失则打印清单并以退出码 1 结束；不写任何文件，也不比对存档 .config 里的 CONFIG_PACKAGE_*。
   - 因此「存档 .config 原样拷进拷出」的约束不受影响。
2. **旧位置的手工存档（如 targets/n60pro-237/.config）只提示，不提供收编命令**。迁移时打印一行提示，用户自行 cp 到 targets/<owbm>/<board>_<subtarget>/.config。

### 实现方拍板

3. **targets/<owbm>/packagelist.txt 保留为「种子模板」**：target add 仍写这里；某个 OpenWrt target 目录没有 packagelist.txt 时从种子复制过去（首次识别、target add 后选第一个 target 时都会发生）。上文「提示可删」的说法作废。
4. **target init 的新行为**：克隆完成后，若 CONFIG_OWRT_TARGET 已选且该 target 有存档，自动把存档 load 进新树并打印；否则提示「源码已就绪，请 owbm target config 配置后 owbm target save」。删除原 sync_package_config 调用，改为第 3 条的种子复制。
5. **新克隆树里没有 .config 的分支**：切到无存档 target 时，若 srcs/<owbm>/.config 存在则改名成 .config.bak-<旧target>-<时间>，不存在则跳过备份、只打印提示。
6. **bin/targets/*/config.buildinfo 不参与迁移**：它不是完整 .config（几 KB），与约束冲突，列为非目标。已构建过的 target 在存档建好之前显示 [无存档]，需要重新 menuconfig。
7. **固件判定口径**：只查当前 owbm + OpenWrt target 对应的 bin/targets/<board>/<subtarget 或 board>/（无 subtarget 时少一层），候选后缀以 targets/immortal/custom/bash_cp.sh 为准：*-sysupgrade.bin、*-sysupgrade.itb、*-sysupgrade.img.gz、*-efi.img.gz，按 mtime 取最新；找不到则 FIRMWARE 为空并提示。绝不跨 target 查找。
8. **冒烟验证不得损坏正在用的配置**：测试前把 srcs/immortal/.config 复制到 /tmp/owbm-smoke-<时间>.config，测试后还原并比对 sha256，结束状态必须与测试前一致。

## 评审后的实现更正（2026-11-30 深夜）

1. **「无 SUBTARGETS 的板子」这条前提在本源码树里不成立**：armsr、octeon、starfive 的 Makefile 里没有 SUBTARGETS:=，但它们通过 board/sub/target.mk 目录派生 subtarget（与 include/target.mk 的规则一致）。扫描器已补上这条回退：无 SUBTARGETS 时枚举 board/*/target.mk。因此本树里实际是 armsr/armv7、armsr/armv8、octeon/generic、starfive/generic。上文「目录名就是 board、bin 路径少一层」的规则仍然保留给真正没有 subtarget 的板子。
2. **保存一律以 .config 内容为准**：不只 target save，交互式「保存并切换」与 target use --save 也走内容识别（detect_from_config_anywhere），识别结果与状态不一致时打印提示并把状态改成识别结果；识别不出唯一 target 就报错且不改任何文件。
3. **迁移删除 CONFIG_PACKAGE_* 前会先把根 .config 备份成 .config.owbm-migrate-时间戳** 并打印路径。
4. **owbm target list 只读**：迁移只发生在 select / target use / target init，--plain 输出保持纯净供补全消费。
5. **切换 owbm 目标时清空 CONFIG_OWRT_TARGET**，随后按新源码树的 .config 重新识别。
