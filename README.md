# Antigravity_Panel

[中文官网](https://dickey007s.github.io/Antigravity_Panel/) · [English website](https://dickey007s.github.io/Antigravity_Panel/en/) · [Download for Windows](https://github.com/Dickey007s/Antigravity_Panel/releases/latest/download/Antigravity_Panel_Setup.exe)

Windows 托盘工具：切换 Antigravity 账号、查看额度。打开时显示液态玻璃面板，关闭时释放 WebView2。

Unofficial Windows tray companion for switching Antigravity accounts and viewing quota. Not affiliated with Google.

## 下载和安装 / Download

在仓库的 **Releases → Latest** 下载 **`Antigravity_Panel_Setup.exe`**。一个 x64 安装包同时支持 English / 简体中文，按当前用户安装。软件内可在「设置 → 语言」重新选择。

Download the x64 installer from the latest release, then choose English or Simplified Chinese. Windows 10/11 and Microsoft Edge WebView2 are required.

登录 Antigravity 后，在面板点击「添加当前 Antigravity 账号」。使用托盘图标或默认快捷键 `Alt+A` 打开面板。拖动标题栏可跨屏吸附；不想失焦收起可开启「固定面板」，面板持续显示时也会持续渲染。

Sign in to Antigravity before capturing the current account; open the panel from the tray or with `Alt+A`.

## 更新与兼容性 / Updates

已绑定发布仓库的构建会在启动时向 GitHub 安静检查一次。也可在「设置 → 检查更新」手动检查；有新版时点「更新」会在浏览器打开官方安装包下载。软件不会自动执行下载的文件。

Repository-bound builds check once at startup without showing a window for the check. Install updates manually using the official release asset.

登录和额度功能依赖已安装的 Antigravity，更新可能改变兼容性。公开构建不附带第三方 OAuth 客户端凭据：已失效的会话请先在 Antigravity 重新登录，再同步账号。后台检查不发送账号或登录数据；本地账号配置和 Windows DPAPI 加密凭据保存在 `%USERPROFILE%\.agy-accounts`，不在源码或安装包中。报错截图请遮挡邮箱、凭据和日志里的个人信息。

## 从源码构建 / Build

Windows x64，安装 Node.js 24、Rust stable MSVC 工具链，以及 Visual Studio Build Tools 的 C++ 桌面开发和 Windows SDK。

```powershell
npm ci --include=dev
cargo test --locked --manifest-path src-tauri/Cargo.toml --lib
npm run build:installer
```

安装包输出到 `dist/Antigravity_Panel_Setup.exe`，旁边有 `SHA256SUMS.txt`。没有指定发布仓库的本地构建不会联网检查更新。开发可使用 `npm run dev`。完整发布步骤见 [RELEASING.md](RELEASING.md)。

## License

Project code: [MIT](LICENSE). Geist and Geist Mono: [SIL Open Font License 1.1](src/assets/fonts/OFL.txt). The locally bundled Chinese subset uses [Noto Sans SC under OFL 1.1](src/assets/fonts/OFL-NotoSansSC.txt); it makes no online font requests. The Antigravity icon identifies the supported application; this is not an official Google product.
