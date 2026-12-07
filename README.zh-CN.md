# System35-rs

<p><a href="README.md">English</a> | <a href="README.zh-CN.md">简体中文</a></p>

用 Rust 重写的 AliceSoft System 3.5 视觉小说引擎，第一部目标是《鬼畜王ランス》（1996）。

**进度：** 还没完成。M0 到 M5 已完成，M6 完整通关还没开始。见[里程碑](#里程碑)。

### 现在能用的

- Windows 上把 `System35-rs.exe` 放在官方包的 `DISC.cue` 和 `DISC.img` 旁，双击就能开始。游戏文件直接从镜像读取，没有控制台窗口，不用挂载虚拟光驱，也不用开别的程序。已有 `GAMEDATA` 目录也能用，见[无参数启动](docs/cli.md)。
- 可缩放窗口、鼠标输入，按时间播放调色板渐变、展开效果和等待。
- WAV 音效，以及从玩家自己的光盘镜像或抓轨音乐播放的 CD 音乐。
- 原版菜单栏、对话框和设置。
- 存档沿用原版 ASD 格式，可以和原版互相复制。光盘布局存在 CUE 旁的 `savedata`，散文件布局存在 ALD 旁。设置是同目录的文本文件，不读写注册表。没有控制台时，提示写进同目录的 `system35.log`。见[存档与设置](docs/formats/asd.md)。
- 命令行工具能列出和解包 ALD、反汇编 SCO、在终端跑剧本，并用原生 GDI 字体输出索引色 PNG。

### 已经验证的

- 两套日文剧本都能到达第一个菜单，再推进一周。
- 开场、菜单和地图的 12 个稳定检查点与原版逐像素一致。

### 还没做的

- 完整通关。后面的剧情、结局和 CG 还没和原版对照过。
- 只测过《鬼畜王ランス》日文版。
- 窗口和声音只支持 Windows。其他系统只能构建无窗口的命令行工具。

本仓库只有引擎代码，不含任何游戏数据，请自备游戏。

## 结构

| Crate | 作用 |
|---|---|
| `system35-core` | ALD 封包、SCO 剧本、PMS 解码、虚拟机。只用标准库。 |
| `system35-host` | 软件绘图、GDI 文字、PNG、音乐来源和软件混音。 |
| `system35-desktop` | Windows 显示、本窗口输入和 waveOut 输出。 |
| `system35-cli` | `system35` 命令：查看、解包、反汇编、跟踪、出帧、开窗口。`System35-rs` 是同一个程序的玩家版，双击不出控制台窗口。 |

桌面依赖可选。无窗口构建使用 `--no-default-features`。

## 里程碑

1. **M0 封包（已完成）**：ALD 链接表、分卷和解包。
2. **M1 剧本（已完成）**：解码 SCO 页、反汇编、逐字节回编。
3. **M2 文字虚拟机（已完成）**：在终端跑剧本，打印台词，做选择。
4. **M3 画面（已完成）**：索引色渲染、字体、Windows 输入和实时绘制。
5. **M4 声音（已完成）**：PCM 音效、光盘音轨、抓轨音乐和软件混音。
6. **M5 存读档、菜单、设置（已完成）**：兼容 ASD、原版菜单和文件设置。
7. **M6 通关一部游戏**，记在 `docs/games/`。

## 文档

- [`docs/formats/`](docs/formats/)：文件格式。每条结论标明是观察到的（observed）、推出来的（derived）还是推测（inferred）。
- [`docs/games/`](docs/games/)：测过的游戏、文件哈希、结果。
- [CLI 用法](docs/cli.md)：执行剧本、选项、跟踪和限制。

## 查看和解包

```text
cargo run -p system35-cli -- ald list <game>GA.ALD <game>GB.ALD
cargo run -p system35-cli -- ald extract <game>SA.ALD <out-dir> --name ｽﾀｰﾄ.SCO
cargo run -p system35-cli -- ald extract <game>SA.ALD <out-dir> --link 0
```

传入同一卷集引用的全部分卷。文件名最后一个字母决定卷槽（A=1、B=2）。
footer 不一致会明确报告。解包前检查所选路径，已有文件不会被覆盖。
名称按严格 Shift_JIS 解码结果匹配。重名时用 `--link` 选择 `list` 显示的零基索引。

详见 [ALD 格式记录](docs/formats/ald.md)和[鬼畜王回归清单](docs/games/kichikuou-rance.md)。
本地真游戏回归读取 `SYSTEM35_SAMPLES` 指定的样本根目录；没设时打印跳过信息。
仓库只记录计数和哈希。

## 查看剧本

```text
cargo run -p system35-cli -- sco disasm <game>SA.ALD --name SET.SCO
cargo run -p system35-cli -- sco disasm <game>SA.ALD --link 0
cargo run -p system35-cli -- sco text <game>SA.ALD
```

反汇编逐行显示偏移、操作码、解码参数和原始字节。
文本输出包含页号、偏移、文本或选项类型、带引号的文字和原始十六进制字节。
两条命令都接受同一剧本卷集的全部分卷。
`--encoding` 选择文本和源文件名的显示代码页，默认 Shift_JIS。
`--name` 仍按严格解码的 Shift_JIS 封包条目名精确匹配。
变量参数显示 R/V 形式、宽度、高位和后缀。
输出管道关闭时静默成功退出。原始字节始终保留。
静态文本不会求值 H/X 动态插入，也不会执行选项。

两套日文剧本各 201 页均已逐字节回编一致。
支持的头、原版地址、代码与数据边界及文本对照见 [SCO 格式和操作码覆盖](docs/formats/sco.md)。

## 执行剧本

在 Windows 上打开画面：

```text
cargo run -p system35-cli -- play <game>
```

传入完整的 G、S 分卷。字体默认 MS PGothic，`--font` 可选择其他已安装字体。
在地图上右击打开菜单，左击选择。A 的等待标记从匹配的原版 `SYSTEM35.EXE` 读取。
程序在开窗前检查，自动查找数据目录及其上一级。找不到匹配版本时，用 `--runtime` 指定。
窗口和时间参数见 [CLI 用法](docs/cli.md#play-in-a-window)。

在终端输出剧本文字：

```text
cargo run -p system35-cli -- run <game> --input <input-file>
cargo run -p system35-cli -- run <game> --input <input-file> --choices 5 --seed 1 --trace
cargo run -p system35-cli -- run <game> --input <input-file> --max-lines 200
```

数据目录须包含剧本 ALD 分卷。VM 从原版入口开始，按实际顺序输出可见消息缓冲区。
离屏字库预热只出现在 `--trace`，不会混进正文。
选项显示编号并读取 stdin；`--choices` 提供固定答案，用完后停在下一个选项。
`--max-lines` 限制消息数，不计选项标签。跟踪和覆盖报告写到 stderr。
显示代码页默认 Shift_JIS，可用 `--encoding` 选择。
`--input` 文件提供指针和测速答复；桌面参数采用可覆盖的固定值。
存档保存在本次运行的内存中。游戏输入夹具见 [CLI 用法](docs/cli.md)。
当前范围、宿主替代行为和 `--step-limit` 见 [VM 记录](docs/formats/vm.md)。

## 渲染一帧

```text
cargo run -p system35-cli -- render <game> --at title --out title.png
cargo run -p system35-cli -- render <game> --input <input-file> --at message:1 --out message.png
```

传入完整的图像和剧本 ALD 分卷。`--font` 可覆盖默认的 MS PGothic。
缺少所选日文字体时会明确报错。渲染器保留调色板索引，不进行实时播放。
详见 [CLI 用法](docs/cli.md#render-indexed-frames)和[画面语义](docs/formats/graphics.md)。

## 参与贡献

我们最需要的是其他作品的测试反馈。如果你手上有 System 3.5 引擎的游戏，欢迎试着运行一下，然后[提交 issue](https://github.com/Plastic-time/System35-rs/issues/new/choose)，告诉我们能运行到哪一步。可以附上截图，但请不要包含露骨内容，也不要上传游戏文件或发布下载链接。想参与开发的话，请看 [CONTRIBUTING.md](CONTRIBUTING.md)。

如果这个项目对你有帮助，欢迎点个 Star，让更多人看到它。

## 声明

本项目为非官方项目，与 AliceSoft 及任何游戏公司均无关联。System 3.5 及各作品名称归各自的权利人所有。

## 许可证

[Apache License 2.0](LICENSE-APACHE) 或 [MIT](LICENSE-MIT)，任选其一。

程序里包含 [Symphonia](https://github.com/pdeljanov/Symphonia)，用来解 FLAC、Ogg Vorbis 和 MP3 音乐，它使用 Mozilla Public License 2.0。
