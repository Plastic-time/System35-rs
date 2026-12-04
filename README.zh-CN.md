# system35-rs

<p><a href="README.md">English</a> | <a href="README.zh-CN.md">简体中文</a></p>

用 Rust 重写的 AliceSoft System 3.5 视觉小说引擎，第一部目标是《鬼畜王ランス》（1996）。

**进度：** M0 封包读取器待评审。CLI 已能列出和解出 ALD 卷集，还不能运行游戏。见[里程碑](#里程碑)。

本仓库只有引擎代码，不含任何游戏数据，请自备游戏。

## 结构

| Crate | 作用 |
|---|---|
| `system35-core` | ALD 封包、SCO 剧本、虚拟机。只用标准库。 |
| `system35-cli` | `system35` 命令：查看、解包、反汇编、跟踪。 |

窗口、渲染、声音的宿主 crate 从 M3 开始加。

## 里程碑

1. **M0 封包（待评审）**：ALD 链接表、分卷和解包。
2. **M1 剧本**：解码 SCO 页，反汇编。
3. **M2 文字虚拟机**：在终端跑剧本，打印台词，做选择。
4. **M3 画面**：PMS/QNT/VSP 图像、立绘、文字框、字体。
5. **M4 声音**：WAV 音效、音乐轨、MIDI。
6. **M5 存读档、菜单、设置。**
7. **M6 通关一部游戏**，记在 `docs/games/`。

## 文档

- [`docs/formats/`](docs/formats/)：文件格式。每条结论标明是观察到的（observed）、推出来的（derived）还是推测（inferred）。
- [`docs/games/`](docs/games/)：测过的游戏、文件哈希、结果。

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

## 许可证

[Apache License 2.0](LICENSE-APACHE) 或 [MIT](LICENSE-MIT)，任选其一。
