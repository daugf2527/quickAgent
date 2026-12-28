# 双截龙 2 第一关：V5 视觉动作头实测

环境：QuickAgent `859503b` 加本次示例改动，Windows x64，TetaNES 1.0.0，中文简体《双截龙2 - 复仇》，默认单人开局。仅使用本机 ROM；不包含 ROM 或示范录像。此为无头示例，不会改变图形界面游戏机的默认控制方式。

## 结论与限制

- 原 V5 SelfLearn `--pause-ask-repl`，start，关闭教师，1,400 个决策步后 `safety_cap`，未通关。原模型和新动作头每步帧数不同，不能直接按步数比较速度。
- 新动作头：0 / +13 / +21 / +71 帧，分别在 9,404 / 9,391 / 9,383 / 9,333 个控制帧后过关。+150 帧压力测试第一段未通过，约 16,000 帧停止。前四个扰动都发生在示范首次移动之前；与录制对齐后，四局直到过关的逐帧按键差异均为 0。它学会的是一条固定路线，不是随机局面的可靠打法。
- 验收只加载 ROM 与两份权重，从硬重置开始；固定菜单按键跳过片头，进入第一关后只使用画面、短期视觉历史与已输出按键。没有载入存档、示范动作或 Qwen4。RAM 仅用于旁路统计与判定结束，不输入策略。每次预测 8 帧；首次移动之前逐帧重判。
- 标准局：第 7,078 帧出现 50 HP 敌人，7,910 帧清零；8,348 帧出现 40 HP Boss，9,040 帧清零；9,404 帧 `0x37=0x80`。松开手柄后，转场标志复位，滚屏从 `[255,2,223]` 切换到 `[0,0,224]`，HP 从 100 回至 127，出现两个 15 HP 新敌人，HUD 连续可见 60 帧。生命计数未减少。原绿色像素规则在这个版本上未触发，不作为新入口的判据。

## 复测与训练

从仓库根目录启动。PowerShell 示例；`$rom` 与 `$demo` 只指向用户自己的本地文件。复测不需要 `$demo`、Python 或 GPU。这里只测试示例，不是桌面端 2P 自动控制功能。

```powershell
$rom = 'D:/enterpriseProject/nesRoms/roms/双截龙2 - 复仇 (简)'
$v5 = 'models/hermitcrab/dd2/dd2_visual_brain_v5_selflearn.hvis'
$head = 'models/hermitcrab/dd2/stage1.dd2head'
$exe = 'target/investigations/dd2-stage1-my7688vh/stage1.exe'
& $exe --stage1 $rom $v5 $head target/dd2-repeat 0 13 21 71
```

如果本机没有实验二进制，可从源码构建：

```powershell
cargo build -p qa-plugin-nes --release --example hermitcrab_dd2_visual_brain --target-dir target/dd2-local
$exe = 'target/dd2-local/release/examples/hermitcrab_dd2_visual_brain.exe'
```

重新训练（Python 需 PyTorch；`samples.bin` 可移至训练机）：

```powershell
$demo = 'D:/project/bert-simple/data/nes_traces/double_dragon_full_02.qarec'
& $exe --extract-stage1 $rom $v5 $demo target/dd2-train
python scripts/train_dd2_apprentice.py target/dd2-train/samples.bin target/dd2-train/new.dd2head
& $exe --stage1 $rom $v5 target/dd2-train/new.dd2head target/dd2-retest 0 13 21 71 150
```

任何一个指定的起点没有通过都会返回非零状态，逐局结果写入 `j<延迟帧数>/result.log`。`actions.bin` 是实测输出，不是推理输入。

## 训练信息

- 冻结 201 上的 `dd2_visual_brain_v5_selflearn.hvis`，4 例 parity 最大绝对误差 `1.907e-6`。新增 1,600 → 384 → 256 → 48 的短时动作预测头，725,680 个可训练参数。单条成功示范产生 1,281 条样本；A100 上第 150 步训练集错误块 0，最小符号间隔 2.336。没有独立验证集，训练误差不是通关率。
- 原 V5、教师和模拟器均未被回写。201 实验目录 `/root/hermitCrab_v2/experiments/dd2-stage1-my7688vh/`，`head1.log` 是训练记录，`head1.bin` 是本地 `stage1.dd2head` 同一权重。仅上传特征与训练/比对资料，未传 ROM。
- V5 SHA-256 `80fbd8b423d6fd2cba4ea4fbf6f8f00f7cb2f8c1a7c38fe14a592e500e2c0821`
- 动作头 SHA-256 `0045991b1c3dec20a0a7a0e5336476b3eb8fa28d3e5fda201c8dfd43bb3bc3c3`
