<h1 align="center">System35-rs</h1>

<p align="center">
  <a href="https://github.com/Plastic-time/System35-rs/actions/workflows/ci.yml"><img src="https://github.com/Plastic-time/System35-rs/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="#许可证"><img src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue" alt="License: MIT OR Apache-2.0"></a>
  <img src="https://img.shields.io/badge/rust-1.90%2B-orange" alt="Rust 1.90+">
</p>

<p align="center"><a href="README.md">English</a> | 简体中文</p>

**System35-rs** 是用 Rust 重写的 AliceSoft System 3.5 视觉小说引擎，第一部目标是《鬼畜王ランス》（1996）。它读取游戏原版的封包和编译好的剧本，在自己的虚拟机上运行，画面、声音和存档也都由自己处理。

<table>
  <tr>
    <td align="center" width="50%"><img src="docs/images/title.webp" alt="《鬼畜王ランス》标题画面，运行于 System35-rs" width="100%"><br><sub>标题画面</sub></td>
    <td align="center" width="50%"><img src="docs/images/scene.webp" alt="《鬼畜王ランス》开场剧情，运行于 System35-rs" width="100%"><br><sub>开场剧情</sub></td>
  </tr>
</table>

<p align="center"><sub>《鬼畜王ランス》在 System35-rs 中运行的画面。美术素材版权归各自的权利人所有。</sub></p>

本仓库只有引擎代码，不含任何游戏数据，请自备游戏。

> [!NOTE]
> System35-rs 还没完成。《鬼畜王ランス》能直接从光盘镜像启动，播放音效和 CD 音乐，进入战略地图，并按原版格式存档。剧情后面用到的一些指令还没实现，所以还不能玩到结局。想解包、读剧本、关注进度或参与开发的话，现在已经可以用了。

## 功能状态

| 部分 | 状态 | 说明 |
|---|---|---|
| ALD 封包 | 可用 | 列出和解包，支持分卷 |
| SCO 剧本 | 可用 | 反汇编；全部 201 页逐字节回编一致 |
| 光盘镜像 | 可用 | 直接从 `DISC.cue` 和 `DISC.img` 读取游戏文件，不用挂载虚拟光驱 |
| 文字模式 | 可用 | 在终端里跑剧情，输入数字做选择 |
| 窗口 | 预览 | 仅 Windows。可缩放，支持窗口和全屏，鼠标操作 |
| 画面 | 部分 | PMS 图片、调色板渐变、展开效果、等待和原生 GDI 文字。少数绘图指令（CL、CM、CP、CD 和部分特效变体）还没做 |
| 声音 | 预览 | WAV 音效；CD 音乐来自光盘镜像或抓轨的 WAV/FLAC/Ogg/MP3；软件混音 |
| 存档 | 可用 | 原版 ASD 格式，存档可以和原版互相复制 |
| 菜单、设置 | 可用 | 原版菜单栏和对话框。设置是文本文件，不读写注册表 |
| 完整通关 | 未完成 | 见[测试过的游戏](#测试过的游戏) |
| 其他平台 | 未完成 | 只有窗口和声音输出依赖 Windows。封包、剧本、文字模式和无窗口渲染都不依赖 |

## 测试过的游戏

| 游戏 | 版本 | 标题 | 开场 | 地图第一回合 |
|---|---|:---:|:---:|:---:|
| 鬼畜王ランス（1996） | 日文光盘版 | 是 | 是 | 是 |
| 鬼畜王ランス（1996） | 日文光盘版加随盘更新 | 是 | 是 | 是 |

两个版本共 12 个稳定画面和原版引擎对比过：标题、前三句对白、第一个菜单和第一回合结束后的地图，全部逐像素一致。每回合都直接结束的无窗口运行能推进到 5 月第 4 周，然后停在还没实现的 `MP` 指令。还没有人用这个引擎把游戏玩到结局。本作仅限成人。测试所用文件和哈希见 [`docs/games/`](docs/games/kichikuou-rance.md)。

## 快速上手

需要 Rust 1.90 或更新版本。

```sh
git clone https://github.com/Plastic-time/System35-rs
cd System35-rs
cargo build --release
```

在 Windows 上游玩：把 `target/release/System35-rs.exe` 复制到官方包里 `DISC.cue` 和 `DISC.img` 所在的文件夹，双击即可。不会出现控制台窗口。存档和设置写在同一文件夹的 `savedata` 里。没有控制台时，提示写进那里的 `system35.log`。

在终端里，下面的 `game-dir` 可以是这个文件夹、含 `GAMEDATA` 的文件夹，或 CUE 文件本身。终端和无窗口命令从输入文件读取指针和测速答复；《鬼畜王ランス》用的输入文件已经在仓库里。

```sh
# 打开窗口游玩（Windows）
cargo run --release --bin system35 -- play "game-dir"

# 在终端里读剧情
cargo run --release --bin system35 -- run "game-dir" --input crates/system35-cli/tests/data/kichikuou-input.txt

# 不开窗口，渲染一帧
cargo run --release --bin system35 -- render "game-dir" --input crates/system35-cli/tests/data/kichikuou-input.txt --at title --out title.png

# 查看解出来的封包和剧本
cargo run --release --bin system35 -- ald list "GAMEDATA/鬼畜王GA.ALD" "GAMEDATA/鬼畜王GB.ALD"
cargo run --release --bin system35 -- sco disasm "GAMEDATA/鬼畜王SA.ALD" --link 0
```

全部命令见 [docs/cli.md](docs/cli.md)。

## 结构

| Crate | 作用 |
|---|---|
| `system35-core` | ALD 封包、SCO 剧本、PMS 图片、ASD 存档和虚拟机。只用标准库，不写 `unsafe` |
| `system35-host` | 软件绘图、GDI 文字、PNG、音乐来源和软件混音 |
| `system35-desktop` | Windows 窗口、菜单、输入和 waveOut 输出 |
| `system35-cli` | `system35` 命令，以及给玩家用、不带控制台窗口的同一程序 `System35-rs` |

桌面依赖可选。无窗口构建使用 `--no-default-features`。

格式和引擎行为都有详细记录：[ALD](docs/formats/ald.md)、[SCO](docs/formats/sco.md)、[虚拟机](docs/formats/vm.md)、[图片](docs/formats/images.md)、[画面](docs/formats/graphics.md)、[声音](docs/formats/audio.md)、[存档与设置](docs/formats/asd.md)、[桌面输入](docs/formats/desktop.md)、[光盘镜像](docs/formats/iso9660.md)和[时间](docs/formats/time.md)。每条结论都标明是观察到的（observed）、推出来的（derived）还是推测（inferred）。

## 路线图

- [x] M0 封包
- [x] M1 剧本
- [x] M2 文字虚拟机
- [x] M3 画面和窗口
- [x] M4 声音
- [x] M5 存读档、菜单、设置
- [ ] **M6 通关《鬼畜王ランス》**，记在 `docs/games/`

## 参与贡献

我们最需要的是其他作品的测试反馈。如果你手上有 System 3.5 引擎的游戏，欢迎试着运行一下，然后[提交 issue](https://github.com/Plastic-time/System35-rs/issues/new/choose)，告诉我们能运行到哪一步。可以附上截图，但请不要包含露骨内容，也不要上传游戏文件或发布下载链接。想参与开发的话，请看 [CONTRIBUTING.md](CONTRIBUTING.md)。

如果这个项目对你有帮助，欢迎点个 Star，让更多人看到它。

## 声明

本项目为非官方项目，与 AliceSoft 及任何游戏公司均无关联。System 3.5 及各作品名称归各自的权利人所有。

## 许可证

[Apache License 2.0](LICENSE-APACHE) 或 [MIT](LICENSE-MIT)，任选其一。

程序里包含 [Symphonia](https://github.com/pdeljanov/Symphonia)，用来解 FLAC、Ogg Vorbis 和 MP3 音乐，它使用 Mozilla Public License 2.0。
