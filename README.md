# SnappyShot

专为 **Ubuntu 24.04 (GNOME 46 + Wayland)** 打造的高性能截图、标注、贴图、滚动长截图与离线 OCR 工具，主程序采用 **Rust (`eframe` / `egui` + `tiny-skia` + `ab_glyph` + `zbus`)** 构建，配合轻量级 GNOME Shell 扩展实现零授权弹窗、毫秒级瞬时抓屏。

## 核心特性

- **零弹窗瞬时抓屏 & 窗口自动吸附**：通过本地 GNOME Shell 46 扩展 `snappy-shot@zxf.local` 直接调用 `Shell.Screenshot` 与窗口几何信息，悬停即吸附窗口，拖框自由选区，按住 `Shift` 锁定 `1:1` 正方形。
- **多显示器与 `/dev/shm` 内存盘中转**：按鼠标所在显示器自动切片显示，临时图像走 `/dev/shm` 内存盘。
- **像素级放大镜与取色器**：15×15 像素放大镜，实时显示坐标与 `#RRGGBB` 色值（按 `C` 复制色值）。
- **丰富标注 & 二次编辑**：
  - 支持 **选区 (`V`)、矩形 (`R`)、椭圆 (`E`)、箭头 (`A`)、画笔 (`B`)、荧光笔 (`H`)、实时马赛克 (`M`)、实时模糊 (`L`)、文字 (`T`)、序号 (`N`)**。
  - 支持 `Ctrl+Z` 撤销、`Ctrl+Y` / `Ctrl+Shift+Z` 重做，以及在选区模式下点击已有标注拖动改位或 `Delete` 删除。
- **圆角阴影渐变美化**：一键套用 `Ocean` / `Sunset` / `Mint` / `Slate` 渐变背景、圆角与柔和投影。
- **桌面置顶贴图 (`Ctrl+P` / `--paste`)**：无边框置顶悬浮，支持滚轮缩放、`Ctrl+滚轮` 调透明度、右键 OCR / 美化 / 鼠标穿透开关；支持 `--paste` 直接将剪贴板图片或文本贴到桌面。
- **滚动长截图**：框选区域后点击工具栏「长截图」，向下滚动目标窗口自动垂直拼接。
- **离线 RapidOCR & 一键自动脱敏**：内置常驻 Unix Socket RapidOCR 服务（Tesseract 兜底），支持异步 OCR 识别与「脱敏」自动扫描密钥/邮箱/手机号/IP 打码。
- **历史画廊 & 设置面板**：自动缓存最近 20 张截图（`--gallery` 可视化网格浏览），配置持久化至 `~/.config/snappy-shot/config.json`。
- **GNOME 顶部状态栏托盘菜单**：扩展内置原生顶栏图标，支持一键触发截图、全屏、延时 3 秒、恢复上次选区、剪贴板贴图与历史画廊。

## 命令行用法

```bash
snappy-shot                  # 抓屏并进入交互式截图遮罩
snappy-shot --delay 3        # 延时 3 秒后抓屏（适合截右键菜单/Tooltip）
snappy-shot --repeat         # 恢复上次选区坐标
snappy-shot --paste          # 直接将剪贴板图片或文字生成桌面贴图
snappy-shot --gallery        # 打开最近 20 张历史截图画廊
snappy-shot --history [IDX]  # 查看历史路径或直接贴图打开第 IDX 张
snappy-shot --pin <PNG>      # 将指定 PNG 图片作为置顶贴图打开
```

## 常用快捷键

- `Print` / `Ctrl+Alt+A`：启动截图
- `Enter` / 双击选区：复制截图到剪贴板并退出
- `Ctrl+S`：保存到 `~/Pictures/Screenshots/`（可配置）
- `Ctrl+P`：生成桌面置顶贴图
- `Ctrl+O`：OCR 识别选区文字并复制
- `F3`：恢复上次选区
- `方向键` / `Shift+方向键` / `Ctrl+方向键`：1px 微调 / 10px 移动 / 单边扩缩选区
- `Esc` / 右键：退出或取消当前操作

## 构建与安装

```bash
./scripts/install.sh
```
