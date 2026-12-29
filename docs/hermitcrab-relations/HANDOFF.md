# 寄居蟹训练与验证交接 · DD2、R1–R16、下一步 R17

**交接点：R16 已完成；R17 是待验证方案，没有训练结果。** 本文按 2026-12-28 的实验快照整理。要在另一台电脑接着做，先跑第 1 节，再看第 5 节。老报告保留了当时的路径和“仅有样例权重”等描述；本次补档后的文件以 [handoff.json](handoff.json) 为准。无需带走当前工作区、聊天记录或 `target/`。

目标是让寄居蟹发现关系、验证作用、记住失败，并在获得新知识后重开旧问题。**当前最值得保留的是未完成的证据，不是无条件坚持。** R9 已经做过按新增许可恢复；R16 只测试了中断时怎样保存对象状态。没有一轮证明了通用常识推理、自然情绪或游戏泛化。新头均为隔离实验，未替换 QuickAgent 默认 HCE1/HCOM1、推理层或游戏控制器。

## 1. 明天换机：先验收，不要先重训

**取代码。** 从有权访问的 QuickAgent 仓库获取 `origin/feat/context-as-code-v2`，不是 main。新克隆时把下面的地址占位符换成该仓库的克隆地址（旧机用 `git remote get-url origin` 查看，凭据另配，不写进文档）。已有副本先保存本机更改，再 `git fetch origin`、`git switch feat/context-as-code-v2`、`git pull --ff-only`；分叉时停止，不强推、不重置。用 `git log -1 -- docs/hermitcrab-relations/HANDOFF.md` 定位交接提交。

```sh
git clone --branch feat/context-as-code-v2 --single-branch <QuickAgent仓库地址> QuickAgent
cd QuickAgent
python -B scripts/hermitcrab_relations/handoff.py
python -B -m unittest discover -s scripts/hermitcrab_relations -v
```

- 在仓库根目录执行。下文 `python` 指选定环境中的 Python 3.10（Linux 可换 `python3`，Windows 可用 `py -3.10`）。**仅校验与单元测试不需要 GPU、PyTorch、Qwen、ROM 或 201**。本交接快照预期 `OK: 214 files; R8-R16: 84 fitted checkpoints` 和 88 项测试通过。若新增测试，数量可以增长。
- 214 项＝210 个归档文件、2 个仓库已有主模型和 2 个 DD2 权重。校验脚本还会对照 R8–R16 的 `fit.json` 检查训练源码和每组权重哈希。`*.pt`、压缩包、JSON 不要重新保存；Python 训练脚本须保持 LF。若摘要不符，先在新克隆排查是否误用旧轮、换行转换、下载不完整或改了冻结脚本，不要改 PIN 来让测试通过。不要从不可信渠道加载模型。
- **仅接续 R17**：保留 `scripts/hermitcrab_relations/`、整个 `docs/hermitcrab-relations/`、仓库 `models/hermitcrab/`。R8–R16 所需的既有模型、教师缓存、种子、数据生成器和审计均在仓库。无需从 R1 开始训练，不需要在线教师，也无需取 R7 的大型特征。新工作建议从该提交另开分支，新建 `r17_*.py`，不直接改 R9/R10/R16 的冻结实现。

### 1.1 环境与服务器

201 使用 Linux x86_64、Python 3.10.12、PyTorch 2.2.0+cu121、CUDA 12.1、Pillow 11.2.1、A100 80GB PCIe。旧环境的 NumPy 2.2.6 有 ABI 警告；实验未调用 NumPy 桥。新虚拟环境建议 NumPy 1.26.4，避免改动 201 的共享环境。下列为新环境安装建议，不是声称已在每种平台重装过。PyTorch 2.2.0 只用于隔离复现历史可信文件。不要为这些实验降级正式服务。

```sh
python -m venv .venv-hc
# Linux: source .venv-hc/bin/activate   |   PowerShell: .\.venv-hc\Scripts\Activate.ps1
python -m pip install numpy==1.26.4 Pillow==11.2.1
# Linux/Windows NVIDIA，要求驱动支持 CUDA 12.1；只做 CPU 回放可换为 /whl/cpu
python -m pip install torch==2.2.0 --index-url https://download.pytorch.org/whl/cu121
python -c "import torch; print(torch.__version__, torch.version.cuda, torch.cuda.is_available())"
```

- 无 NVIDIA 的电脑用 CPU 验收或从新电脑连接 201。macOS 用平台提供的兼容 PyTorch 包；推荐用 201 复现 CUDA 训练。R8–R16 训练器中有直接指定 `cuda` 的实现，不能都靠 `--device cpu` 切换。无需安装 Transformers、拉取 Qwen4 权重或启动推理服务。
- 201 为内网 `10.10.10.201`，训练根 `/root/hermitCrab_v2`，历史实验在 `experiments/`。另一台电脑需有内网/VPN 和已授权的 SSH/SFTP 配置；Git 不迁移私钥、密码、工作台连接或模型服务凭据。QuickAgent 仓库和这个训练根是**两棵不同的目录**。在 201 单独克隆 QuickAgent，或把上述三个目录按相同相对路径上传到新的工作目录；不要覆盖原始实验或把整个训练根提交进 Git。
- 用 `nvidia-smi` 核实空闲显存、占用和调度安排。历史常用物理卡 2，不保证明天空闲。选定空闲卡再设置 `CUDA_VISIBLE_DEVICES`；脚本中 `cuda:0` 指进程可见第一张卡。输出目录每次取新名字，训练、回放、审计按顺序串行，记录退出码及日志；失败后保留部分产物，不能当作正式结果。

### 1.2 用已归档权重做 R16 全量回放（CPU 即可）

```sh
# Linux；PowerShell 对应 $env:OMP_NUM_THREADS='2' 和 $env:CUBLAS_WORKSPACE_CONFIG=':4096:8'
export OMP_NUM_THREADS=2 CUBLAS_WORKSPACE_CONFIG=:4096:8
python -B scripts/hermitcrab_relations/handoff.py --replay target/investigations/hc-r16-check-01
```

脚本拒绝已存在的输出目录，先核对材料，再加载 R15 的三个 `combined` 和 R16 的十二套权重，运行 [回放](../../scripts/hermitcrab_relations/r16_replay.py) 与 [独立判题](../../scripts/hermitcrab_relations/r16_audit.py)。最终应打印 `R16 verified 14112` 和 `R16: all seven score tables and paired comparisons match`。复核 14,112 条 × 32 步＝451,584 次选择；另有 1,728 条换时钟诊断。比较的是 `report.json` 的 `splits`，不是带压缩时间戳的文件哈希。若内部审计正常但指标不匹配，先对比 PyTorch 版本、浮点精度、线程、同分排序和首个分叉决策；不要覆盖基准。

### 1.3 确有必要时，在空闲 A100 重训 R16

以下为 Bash，先把 `GPU` 设为自己获准使用的物理卡号；PowerShell 可把环境变量改成 `$env:名称='值'`，路径直接换成实值。必须让三条命令使用同一个新 `fit` 和同一份原 R15 清单。每次重训都是从随机初始化重建候选价值头，不是继续一个中途优化器状态。

```bash
set -eu
export CUDA_VISIBLE_DEVICES="${GPU:?先选择空闲 GPU}" OMP_NUM_THREADS=2 CUBLAS_WORKSPACE_CONFIG=:4096:8
S=scripts/hermitcrab_relations
D=docs/hermitcrab-relations
O=target/investigations/hc-r16-refit-01
mkdir -p target/investigations
mkdir "$O"
python -Bu "$S/r16_train.py" --prior "$D/r15" --out "$O/fit" >"$O/train.log" 2>&1
python -Bu "$S/r16_replay.py" --prior "$D/r15" --fit "$O/fit" --out "$O/replay" >"$O/eval.log" 2>&1
python -Bu "$S/r16_audit.py" --prior "$D/r15" --fit "$O/fit" --out "$O/replay" >"$O/audit.log" 2>&1
```

验收：训练 1,024 个世界、196,608 个候选、四组各三个种子 15001/15007/15013、24 轮。检查 `fit.json` 的 12 组损失与哈希，再读 `replay/report.json` 和 `replay/audit.json`。同权重重放要一致；换机器重训只做配对指标比较，不要求新权重文件逐字节相同。不要把日志截尾、警告或目录存在视为完成。

## 2. 训练验证时间线：每次解决了什么、还缺什么

每行链接到对应的完整设计、脚本命令和原始指标。所有百分比只在同一评测协议内比较；种子重复不是独立题目，覆盖率不是解题率，设备数不是不同规律种类数。

### A. 从视觉模仿到主动提问

- **[DD2 第一关](../../models/hermitcrab/dd2/README.md)**：原 V5 在 1,400 决策步上限前未过关。冻结视觉特征，用单条示范的 1,281 个样本训练 725,680 参数动作头。标准局 9,404 帧过关，+13/+21/+71 也通过，但对齐后按键与示范无差异，+150 未通过。此结果支持固定路线模仿，不支持学会通用打法。后续单独做未见局面、时序扰动和多示范测试，不与关系学习成绩混算。
- **[R1](r1.json)**：三盏灯、12 种动作、只看终态。冻结 HCE1/HCOM1，训练独立读出；每种选题方式 128 次标注、五种子。未见 6/8 步链上，短题优先 46.66%，不确定度 45.26%，随机删换 20.40%，原题 16.79%。没有证明“越不确定越值得问”。
- **[R2](r2.json)**：改用有限假设枚举、选择候选解释最分歧的初态，CPU 评测。基础组 48 问时 90.22% 对随机 86.93%，36 问反而 62.67% 对 72.44%。一致的简单解释也可能一起错。
- **[R3](README.md)**：先补未见二变量组合，再按分歧挑题；16 个新种子，原链与邻位换序同时验。基础组 60 问全对但随机也满分；稀有触发组从 60 问 95.96% 降到 72 问 92.04%。修复换序闭包引用后重跑，只认 `r3_verified`。保留 [种子 217 的读出快照](adapter.json)。

### B. 经历记忆与文本关系

- **[R4 / HREM1](hrem1/README.md)**：保存每次预测、反例和修订，再决定下一问。混合组 72 问，经历规则 63.84%，覆盖优先 64.18%；连续出错有所改善，但不能替换覆盖基线。
- **[R5 / HREM2](hrem2/README.md)**：从选输入改为选方法，比较安全限制、自由选择与屏蔽经历。混合组 72 问 free 60.10%、cover 60.09%；显式经历增益不稳定。只认 `paired` 六组版，不叠加 `eval` 初版。
- **[R6 / HREM3](hrem3/README.md)**：冻结 R5 和 HCE1，建三份经历索引，不训练新神经网络。576 条轨迹、41,472 次反馈。按同一前缀重算下一问，纯 HCE 改选净损失 110 格，混合检索净增 28 格；相似不代表有用，早期证据太少。该归因不是整段收益。
- **[R7 A/C](r7/README.md)**：20 万对合成指令，整句表征预测同实体差异、跨实体等价、8×8 作用。词和实体双留出，联合组等价 50.44%，真正等价召回仅 2.44%。只认 `matched/`，不使用早期 `data/`。
- **[R7 B](r7b/README.md)**：用整句减去删成分后的向量。跨实体等价从整句 50.22% 到按角色对齐 89.96%，但按出现顺序仅 50.08%，对齐独立词块已到 100%。主要证据指向人工角色先验，不能归功于差分本身。
- **[R7 D](r7d/README.md)**：打乱候选，双向归一化匹配；cross 等价降至 53.21%。事后换邻域准确率 99.96%，显式对应仍仅 58.24%。不能把事后诊断当盲测，分类正确也不能替代对应正确。

### C. 变换、暂停与补知识

- **[R8](r8/README.md)**：用保序展开验证非交换表达式，训练候选排序与等价判断。第一次 8,192 题中发现 168 道多解，废弃 `fit/eval`，重新筛题、训练并独立展开审计。global 首选在 nested 98.35%，hidden 仅 10.76%；括号表示仍是弱点。
- **[R9](r9/README.md)**：冻结 R8 排序器，训练停止和唤醒头，保存推理前缀、失败记录及缺失许可。排除无合法展开前缀的生成器异常后重跑。deep 选择性恢复 1,125/1,202、1,651 次核验；每次都续算 1,187/1,202、9,040 次核验。省计算但漏解 62 条。新增的是操作许可，不是开放常识。
- **[R10](r10/README.md)**：暂停后允许原序继续、归一化复查或等知识。4,004 条暂停轨迹中提前救回 324 条，只有 194 条属于原预算内误停。知识齐备后相对带尾检对照仅多解 4 条，多验 279 次。暂停不等于缺知识。
- **[R11](r11/README.md)**：用 [Qwen4 四条已验恒等式](r11/teacher.json) 干预一批旧题，再测新题。144 批中网络与简单计数选项全同；同主题新题解出 530/576，换主题仅 185/576，低于随机 231/576。教师只提供候选右式，解析并检验后才使用，不执行生成文本；不是蒸馏整套 Qwen 权重。
- **[R12](r12/README.md)**：把已核实的四条恒等式组成有向无环课程图，训练提前学先修课。115,413 条状态动作标签。diamond 新需求覆盖由即时 27.58% 到图网络 56.48%；shift 图网络仅 15.00%，即时 76.56%。目标改为宏编号覆盖，不再是 R11 的解题数。

### D. 从探索动机到对象兴趣

- **[R13](r13/README.md)**：32 轮流式选课，每轮先选再揭晓需求。rapid 探索策略 25.44%，动态网络 18.25%，后者第 2–32 轮没有提前选课；稳定环境探索仅 2.18%。额外 `guard` 为看过结果后的诊断。
- **[R14](r14/README.md)**：加入八维反馈，比较可学衰减、即时、屏蔽和固定衰减。rapid 分别 17.66%、17.63%、17.57%、17.60%，手写 guard 25.53%。没有证明学得的衰减优于规则；`horizon` 是事后诊断。
- **[R15](r15/README.md)**：16 台隐藏设备、18 种候选、每台最多 8 次可观察输入，另留 8 个输入；32 步等预算。唯一候选还须两次后续验证，反例可撤销。无任务时新奇和误差都遍访 16 台，却只正确确认 0.063 和 0 台；组合 2.153、优先验证 2.306。七场景相对纯任务和屏蔽对照的区间都跨零。21 套权重、18,144 条轨迹、580,608 次决策。离线加严门槛不是主动复验。
- **[R16](r16/README.md)**：保留全局状态，把信息增益、未决线索、佐证、停滞、矛盾、完成绑定到对象。每 3 轮强制切换面板，暂停局部衰减 `flat` 正确 2.132 台，持续衰减 `bound` 2.063、共享 2.003、屏蔽 2.028。flat−bound 为 +0.069，按世界配对近似 95% 区间 [0.030, 0.109]，未校正多重比较。无任务且不中断时 flat 2.351，屏蔽 2.358。两种局部模型接续率几乎相同；换时钟是事后干预。首次前缀审计错误比较了不同合法面板，修正后只比较相同可见历史并全量复核。**兴趣状态更新公式是预设的，网络学的是使用状态。**

## 3. 材料清单与依赖路径

所有历史目录相对于 201 的 `/root/hermitCrab_v2/experiments/`。精确到文件的服务器来源、字节数与 SHA-256 在 [handoff.json](handoff.json)，`remote` 相对训练根，`cache201` 键相对 `experiments/`。**Git 是后续实验的基线；201 保留历史过程、额外逐种子快照、拟合日志及大型缓存。** 不要使用按时间排序的“最新目录”猜父版本。

| 阶段 | 201 正式目录 | 仓库侧输入或复跑入口 |
|---|---|---|
| DD2 | `dd2-stage1-my7688vh` | [模型与训练说明](../../models/hermitcrab/dd2/README.md)、[训练脚本](../../scripts/train_dd2_apprentice.py)、Rust 示例与 `dd2/apprentice.rs` |
| R1–3 | `relation-r1-my77jr1f/{r1,r2,r3_verified}` | [R1–3](README.md)、`r1/features.pt`、`r1.json`；完整 R1/R2 中间读出仍在 201，不是后续输入 |
| R4–6 | `hrem1-my78twa2`、`hrem2-my795nle`、`hrem3-my79k2nr` | `hrem1/policy.json`、`hrem2/weights.pt`、`hrem3/bank.json` 及三组 `.pt` 和 `.json.gz`，三个最终账本 |
| R7 A/C、B、D | `r7ac-my7athfv`、`r7b-my7b32rp`、`r7d-my7bgave` | `r7/`、`r7b/`、`r7d/` 含全部 36 套头、归一化参数、压缩语料、清单和报告；另取下列三个大张量 |
| R8–10 | `r8-my7bxmd0/verified_fit`、`r9-my7ch4np/trained`、`r10-my7csy71/fit` | `r8/`、`r9/`、`r10/` 共 24 套；R9 `pending.jsonl.gz`、`stream.jsonl.gz` 和 R10 账本用于理解旧机制，禁止用含真值的审计轨迹训练 |
| R11–13 | `r11-my7d7ckr`、`r12-my7dt3e8`、`r13-my7e6ryy` | `r11/teacher.json` 与三轮 15 套头。R11 依赖 R8；R12、R13 均读 R11 缓存，不需 R11 的训练头 |
| R14–16 | `r14-my7ejsx5`、`r15-my7eskkd`、`r16-my7faumg` | `r14/` 12 套、`r15/` 21 套、`r16/` 12 套。R15 使用 R14 `memory-14009` 的八个系数；R16 使用 R15 清单和三套 `combined` 作回放基线 |

### 3.1 R1–R7 的冻结底座与大缓存

[准备脚本](../../scripts/hermitcrab_relations/handoff.py) 将 `frozen/scripts` 中的五份历史导入依赖、`ref_parity.json`、仓库已有的 `models/hermitcrab/hippo1_clause_256d_v7.hce1`、`hcom1_text_r5c_v3_dyngate.hcom1` 复制到新目录，复原原始 `--root` 布局，并将 `r1.json` 映射为 `r1/report.json`。冻结脚本只作为 Python 导入依赖，不要直接执行其训练主程序。**不需要连接 201 上的默认教师地址。**

```sh
python -B scripts/hermitcrab_relations/handoff.py --prepare target/investigations/hc-inputs-01
```

此后 R1/R6/R7 编码器的 `--root` 为 `target/investigations/hc-inputs-01/frozen`；R2/R3 的 `--r1` 为 `target/investigations/hc-inputs-01/r1`。R4/R5/R6 的 `--features` 可直接指 `docs/hermitcrab-relations/r1/features.pt`；R4 的 `--policy` 指 `hrem1/policy.json`，R5 的 `--fit` 指 `hrem2`，R6 的 `--bank` 指 `hrem3`、`--weights` 指 `hrem2/weights.pt`（均相对本文目录）。完整训练指令见各轮 README。R4 的完整验收可直接运行：

```sh
python -B scripts/hermitcrab_relations/test_hrem.py docs/hermitcrab-relations/hrem1/ledger.jsonl
python -B scripts/hermitcrab_relations/audit_methods.py docs/hermitcrab-relations/hrem2
```

**只有复跑 R7 原始大特征才需另取约 2.74 GB**。SFTP 下载下列三项到本机同一缓存根下，保留对应子目录；或直接在 201 使用原路径，避免网络传输。预留缓存和准备副本合计至少 6 GB，另留训练空间。不要把这些大文件、ROM、用户录像或 SSH 配置推入 Git。

- `r7ac-my7athfv/matched/features.pt` — 109,887,110 字节。
- `r7b-my7b32rp/delta/input.pt` — 969,671,491 字节。
- `r7d-my7bgave/prepared/input.pt` — 1,658,644,896 字节。

```bash
# 在 201 的 QuickAgent 克隆根运行；若已下载，--cache 改为本机缓存根。
I=target/investigations/hc-r7-inputs-01
python -B scripts/hermitcrab_relations/handoff.py --cache /root/hermitCrab_v2/experiments --prepare "$I"
```

预期 217 项校验通过。`$I/r7ac-my7athfv` 对应 B/D 的 `--prior`，`$I/r7b-my7b32rp` 对应 D 的 `--r7b`。A/C、B、D 三组 `--data` 分别指上述三个文件的父目录（使用 `$I` 副本），`--fit` 对应各自实验目录的 `fit/`。不用缓存时可从冻结底座重新编码，但 B/D 会锁定上游数据清单字节哈希，重新压缩的时间戳就可能不同。严格复核请取原始缓存；独立重建要另立实验版本与清单，不得解除旧校验后声称复现。

### 3.2 DD2 独立支线

按 [DD2 操作手册](../../models/hermitcrab/dd2/README.md) 先构建 `qa-plugin-nes` 的 `hermitcrab_dd2_visual_brain` 示例，使用本机授权 ROM 和两份权重复测。历史 PowerShell 示例中的盘符、`stage1.exe` 是旧机路径，新机器用构建输出。重提特征需自己的 `.qarec`；若只重训动作头，可通过已授权 SFTP 取 `dd2-stage1-my7688vh/samples.bin`，SHA-256 见 `dd2Features`，再运行 `python scripts/train_dd2_apprentice.py <samples.bin路径> <新头路径>`。示范、ROM 未收录；没有它们仍可做全部关系实验。`+150` 为已知失败压力组，不要将混跑的非零退出码解释成四个标准起点全失败。

## 4. R8–R16 的可移植重训命令

下列 Bash 函数**只运行传入的一轮**，每次使用归档父权重，避免前一轮重训后浮点或序列化变化破坏后继 PIN。先按 1.3 选择 GPU。`O` 每次换一个空目录名。R8 用 `search` 而非 `replay`；其余依次训练、回放、审计。R13 的 `guard`、R14 的 `horizon` 和 R15 的 `threshold` 属额外分析。所有新输出都在 `target`，不对 `docs` 执行会写文件的审计。

```bash
set -eu
export CUDA_VISIBLE_DEVICES="${GPU:?先选择空闲 GPU}" OMP_NUM_THREADS=2 CUBLAS_WORKSPACE_CONFIG=:4096:8
S=scripts/hermitcrab_relations
D=docs/hermitcrab-relations
T="$D/r11/teacher.json"
O=target/investigations/hc-repeat-01
mkdir -p target/investigations
mkdir "$O"
repeat_round() {
  local n="$1" ev=replay
  local -a p=()
  case "$n" in
    8) ev=search ;;
    9) p=(--prior "$D/r8") ;;
    10) p=(--prior "$D/r8" --prev "$D/r9") ;;
    11) p=(--prior "$D/r8" --teacher "$T") ;;
    12|13) p=(--teacher "$T") ;;
    14) p=(--teacher "$T" --prior "$D/r13") ;;
    15) p=(--teacher "$T" --prior "$D/r13" --fit14 "$D/r14") ;;
    16) p=(--prior "$D/r15") ;;
    *) return 2 ;;
  esac
  local r="$O/r$n"
  mkdir "$r"
  python -Bu "$S/r${n}_train.py" "${p[@]}" --out "$r/fit" >"$r/train.log" 2>&1
  python -Bu "$S/r${n}_${ev}.py" "${p[@]}" --fit "$r/fit" --out "$r/replay" >"$r/eval.log" 2>&1
  python -Bu "$S/r${n}_audit.py" "${p[@]}" --fit "$r/fit" --out "$r/replay" >"$r/audit.log" 2>&1
  case "$n" in
    13) python -B "$S/r13_guard.py" --teacher "$T" --fit "$r/fit" --out "$r/extra" ;;
    14) python -B "$S/r14_horizon.py" "$r/replay" ;;
    15) python -B "$S/r15_threshold.py" "$r/replay" ;;
  esac
}
# 例如只重训 R10：
repeat_round 10
```

## 5. 下一步 R17：新知识能否唤醒真正需要它的旧题？（未执行）

**首个任务不是继续调衰减系数。** 先固定同一批未完成问题，在相同历史上分别给出有用、无关、部分有用或没有新增知识的事件。若一收到任何消息就重试所有题，那只是重算，不是选择性唤醒。R9 已做许可解锁；R17 必须增加未完成原因、内容匹配与机会成本对照，避免重复 R9。

1. **先复刻可检验的暂停点。** 沿用 [R9 未决记忆](../../scripts/hermitcrab_relations/r9_memory.py)、[R10 三态样本](../../scripts/hermitcrab_relations/r10_cases.py)、[R11 教师验证](../../scripts/hermitcrab_relations/r11_teacher.py) 与 [R16 对象状态](../../scripts/hermitcrab_relations/r16_interest.py) 的接口思想。新建 R17 数据生成器和隔离输出，先跑小规模确定性单测，再申请训练卡。R16 是设备任务，不能把它的 25 维打分头直接当作代数题模型。
2. **区分隐藏原因。** 强制中断、主动停滞但现有规则可解、确缺一条或两条知识、已完成、预算内仍不可解。原因只给裁判。策略只保留问题、已验证前缀、失败尝试、可见候选、最后进展、局部状态、剩余预算及推测缺口；序列化再加载后重放。未访问时冻结局部证据，主动失败才累计停滞，已完成题不反复激活。
3. **成对干预。** 同一前缀分叉为无消息、无关消息、表面相似但作用错、有效规则、双缺口只补一条及最终补齐。另设延迟到达与乱序。新知识先独立验真再入库；比较按作用匹配和纯字面/ID 匹配。禁止把真实缺口、正确候选、未来到达顺序、留出答案或旧账本裁判字段送进策略。训练、开发、盲测按底题及同构族分离，不按轨迹行随机拆分。
4. **等成本对照。** 不唤醒、每次全部续算、从头算、定期尾检、R9/R10、按结构匹配、带对象状态的选择性恢复；再做去局部状态、错绑对象、冻结与持续衰减消融。相同题目和事件流，统一扣除检索、复查、前缀重验及证明预算。把等待时长和验证次数分别报告。
5. **预先锁定判据。** 首要指标是相同总预算内新增正确解题数及每百次核验新增解题数；次要指标为无关事件误唤醒、漏唤醒、补齐后恢复延迟、已解题回退、错误知识进入量。按底题先平均种子再做配对区间，列出全量续算上限，分开报告主动停滞和被动中断。若只提高接续率、靠更多算力多解、或不优于简单结构规则，保留简化基线，不宣称学会自主回想。
6. **交付约定。** 保存种子、数据划分与父文件摘要、每次决定前的可见状态、事件及成本账本、独立裁判和对照报告。先证明同可见前缀动作不变、单缺口与双缺口可区分、假知识被拒、预算无超支，再开始多种子训练。报告失败案例及作废目录，未经独立复验不接入正式海马体。

## 6. 本次交接验收范围

本地执行标准库校验、准备目录和 88 项测试。R4 复核 320 条轨迹、23,040 次观测；R5 复核 1,344 条轨迹、96,768 次观测、5,376 个快照。201 使用本次源码及按清单重组的隔离目录，校验含 R7 缓存在内的 217 项输入，用冻结底座生成 12×64 动作表征，并在 CPU 上重放和审计 R16；七组评分表及配对比较与存档一致。本次没有重复训练全部历史轮次，也没有在新机器运行游戏或重新请求教师。其余数字是各轮原始报告，不是本次新试验。
