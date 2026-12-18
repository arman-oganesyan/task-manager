<div align="center">
  <img src="app-icon.png" alt="Task Manager" width="96" />
  <h1>Task Manager</h1>
  <p><strong>适用于 macOS 的系统监视器</strong></p>
  <p>基于 <a href="https://github.com/Abdenasser/neohtop">NeoHtop</a>（MIT）的分支，针对 macOS 和 Apple Silicon 重新设计。</p>
</div>

<p align="center"><a href="README.md">English</a> · <a href="README.ru.md">Русский</a> · <b>简体中文</b></p>

## 功能

- **谁在占用资源。** 按应用、代理和脚本分别显示 CPU、内存、GPU 和网络占用，并附最近几分钟的图表。
- **进程卡片。** 打开的文件和下载、网络连接、本地模型服务器（Ollama、LM Studio、oMLX），可暂停或结束进程。
- **加载了哪个模型。** 从 `config.json`、模型卡、safetensors 索引和 GGUF 文件头读取名称、大小、量化方式、架构和上下文长度。
- **浏览器标签页。** 列出 Chrome 及其他 Chromium 浏览器的标签页，可逐个测量，并可一键打开浏览器自带的任务管理器。
- **网络流量不重复计算。** VPN 和代理程序（Happ、Clash、WireGuard 等）的流量与其转发流量的应用分开显示。
- **温度。** 无需管理员权限即可读取 SMC 的全部传感器：CPU、GPU、内存、SSD、电池、供电。
- **磁盘清理。** 查看占用空间的内容，分析结果在重启后保留。
- **菜单栏概览。** 随时查看实时数据，点击卡片即可打开详情。

界面支持英语、俄语和简体中文：默认跟随 macOS 系统语言，也可以在“设置 → 通用 → 语言”中更改。

## 可选的管理员助手

macOS 不允许普通应用查看其他用户进程（WindowServer、root 服务）的文件、CPU 和内存。你可以在设置中安装一个小助手 `tm-helper`，它以 root 身份作为 launchd 服务运行，并且**只读取数据**：

- 单个进程打开的文件（`lsof`）、本机回环连接以及各进程的计数器（`proc_pidinfo`）；
- 只响应安装它的用户（`getpeereid`），只接受三种固定请求，不经过 shell；
- 不会结束、暂停或修改任何内容。

安装和卸载都通过 macOS 的密码对话框进行，应用本身看不到密码。代码：[`src-tauri/src/bin/tm-helper.rs`](src-tauri/src/bin/tm-helper.rs)、[`src-tauri/src/helper.rs`](src-tauri/src/helper.rs)。

## 构建

需要 Node.js 22、Rust 1.88+ 以及 [Tauri 依赖](https://v2.tauri.app/start/prerequisites/)。

```bash
npm ci
npm run tauri build -- --bundles app
```

生成的应用位于 `src-tauri/target/release/bundle/macos/Task Manager.app`。该构建未使用 Apple Developer ID 签名。

开发：`npm run tauri dev`；测试：`cargo test --manifest-path src-tauri/Cargo.toml`。

## 隐私

系统数据只保存在你的电脑上。只有在构建时设置了 `NEOHTOP_ANALYTICS_ENDPOINT`，才会启用 NeoHtop 的匿名使用统计；否则应用不会发送任何数据。

## 许可证与致谢

MIT，见 [LICENSE](LICENSE)。基于 Abdenasser Elidrissi 及贡献者开发的 [NeoHtop](https://github.com/Abdenasser/neohtop)；NeoHtop 的原始说明见 [docs/NEOHTOP_README.md](docs/NEOHTOP_README.md)。
