# system35-rs

<p><a href="README.md">English</a> | <a href="README.zh-CN.md">简体中文</a></p>

用 Rust 重写的 AliceSoft System 3.5 视觉小说引擎，第一部目标是《鬼畜王ランス》（1996）。

**进度：** 刚起步，还不能运行游戏。见[里程碑](#里程碑)。

本仓库只有引擎代码，不含任何游戏数据，请自备游戏。

## 结构

| Crate | 作用 |
|---|---|
| `system35-core` | ALD 封包、SCO 剧本、System39.ain、虚拟机。只用标准库。 |
| `system35-cli` | `system35` 命令：查看、解包、反汇编、跟踪。 |

窗口、渲染、声音的宿主 crate 从 M3 开始加。

## 里程碑

1. **M0 封包**：读 ALD 链接表和条目。
2. **M1 剧本**：解码 SCO 页和 System39.ain，反汇编。
3. **M2 文字虚拟机**：在终端跑剧本，打印台词，做选择。
4. **M3 画面**：PMS/QNT/VSP 图像、立绘、文字框、字体。
5. **M4 声音**：WAV 音效、音乐轨、MIDI。
6. **M5 存读档、菜单、设置。**
7. **M6 通关一部游戏**，记在 `docs/games/`。

## 文档

- [`docs/formats/`](docs/formats/)：文件格式。每条结论标明是观察到的（observed）、推出来的（derived）还是推测（inferred）。
- [`docs/games/`](docs/games/)：测过的游戏、文件哈希、结果。

## 许可证

[Apache License 2.0](LICENSE-APACHE) 或 [MIT](LICENSE-MIT)，任选其一。
