# 本地依赖（Git Submodule）

本目录管理两个通过 Git submodule 引入的 fork 仓库，不直接提交第三方源码，也不再使用本地补丁目录或准备脚本：

- `vendor/gpui`：[AMagicPear/gpui](https://github.com/AMagicPear/gpui) 的 `netease-music` 分支，基于官方 [zed-industries/gpui](https://github.com/zed-industries/gpui) 发布标签 `v0.3.0`（`531fd5df2f7fb9c6f8406f885c5254dfa5755ba9`）。
- `vendor/ncm-api-rs`：[AMagicPear/ncm-api-rs](https://github.com/AMagicPear/ncm-api-rs) 的 `fix/captcha-login-and-deps` 分支（见根目录 `Cargo.toml` 注释）。

之所以固定在 `v0.3.0` 而不是跟踪上游 `main`，是因为 `gpui-kit 1.2.0` 精确锁定了 `gpui = "=0.3.0"`，而上游 `main` 的 `0.4-dev` 变更会破坏 `gpui-base 1.2.0` 的编译兼容性。

## 初始化与更新

首次克隆仓库时使用：

```bash
git clone --recursive <repo-url>
```

已克隆的仓库中拉取或同步子模块：

```bash
git submodule update --init --recursive
```

上游发布与 `gpui-kit` 匹配的新版本后，可在 `vendor/gpui` 内 rebase 四个本地提交：

```bash
git -C vendor/gpui fetch upstream
git -C vendor/gpui rebase upstream/<tag>
```

如果上游已原生提供某项能力，在 rebase 时直接丢弃对应提交即可；完成后在根目录更新 `Cargo.toml` / `Cargo.lock` 并重新验证。

## `vendor/gpui` 上的 4 个提交

按时间顺序叠在 `v0.3.0`（`531fd5df2f`）之上：

1. `feat(img): add GPU image transformation support on PolychromeSprite`（`52b6fa9`）
   为 `PolychromeSprite` 增加末尾的 `TransformationMatrix`（总大小 `120` 字节，`30 * 4`），同步 Scene 包围盒、Metal / D3D11 / WGPU / WebGL shader 与记录步长。
   由于 `v0.3.0` 上游未对多色精灵做 `tile_texel_centers` 裁剪，此提交在各平台片元着色器中显式将 `tile_position` 限制在 `(origin + 0.5) / atlas_size` 到 `(origin + size - 0.5) / atlas_size` 之间，防止旋转缩放时混入相邻图块颜色。
2. `feat(renderer): add Metal GPU backdrop blur primitive`（`7ffdb7b`）
   新增 `window.paint_backdrop_blur(bounds, corner_radius, blur_radius)`。Metal 后端每帧将 drawable 拷贝到带 mip 链的纹理，按采样间距选取 mip 级别并使用 `mip_filter::linear` 做 17×17 高斯采样。
   `v0.3.0` 默认使用 `Depth32Float` `Memoryless` 深度缓冲和不透明矩形预绘制（opaque-quad depth prepass）；当 `scene.backdrop_blurs` 非空时，此提交跳过该 prepass 并在恢复编码器时清零深度，保证背景模糊能读取到已绘制的完整画面且层叠顺序正确。D3D11 / WGPU 后端目前忽略该批次。
3. `feat(svg): load application fonts from font/ in SVG renderer`（`dae43dc`）
   SVG 文本渲染从应用资源的 `font/` 目录加载字体（用于推荐页日历等图案）。`v0.3.0` 仍使用 `SYSTEM_FONT_DB`，因此保留该提交；升级到引入 `SvgFonts` 的 `v0.4.0+` 后可移除。
4. `feat(text): add CSS-like whitespace collapsing and PreWrap mode`（`ddc16ec`）
   新增基础空白处理（`normal`/`nowrap` 折叠连续空白并丢弃首尾空白，`PreWrap` / `.whitespace_pre_wrap()` 保留空格、制表符和换行并支持软换行），通过稀疏偏移映射和截断范围记录维持原文 UTF-8 字节索引。

根目录 `Cargo.toml` 的 `[patch.crates-io]` 将 `v0.3.0` 下的 18 个 GPUI crate（`gpui`、`gpui-macros`、`gpui_platform*`、`gpui_renderer_d3d11`、`gpui_renderer_wgpu`、`gpui_scheduler`、`gpui_shared_string`、`gpui_util`、`gpui_http_client`、`gpui_refineable`、`gpui_derive_refineable`、`gpui_sum_tree`）统一指向 `vendor/gpui/crates/...`，确保直接与间接依赖共用同一份源码。

## 各能力说明与验证

### GPU 图片变换

```rust
img(url).with_transformation(Transformation::rotate(radians(angle)))
```

复用 GPUI 原有解码与纹理缓存，每帧只更新矩阵；布局和 hitbox 不变，圆角在局部坐标计算，祖先裁剪使用窗口坐标。新增字段时必须同步检查 Metal、D3D11、WGPU 和 WebGL shader。

### 背景模糊

```rust
window.paint_backdrop_blur(bounds, px(12.), px(20.).into());
```

把当前帧已绘制的内容拷到纹理，做 17×17 高斯采样后按圆角遮罩画回原位置，只影响其后绘制的元素。采样器必须使用 `mip_filter::linear`，否则片元中的 `level()` 会被忽略、模糊退化为栅格。

### 文本空白规则

- `normal`（默认）与 `nowrap`：连续空格、制表符、换行折成一个空格，首尾空白丢弃。
- `pre-wrap`（`.whitespace_pre_wrap()`）：保留空格、制表符和换行，超长仍折行。
- CRLF / CR / 换页符统一为 LF；不折叠 NBSP、全角空格等其他 Unicode 空白。
- `TextLayout::len()`、位置查询和命中查询始终使用原文 UTF-8 字节索引；`text()` / `wrapped_text()` 返回排版后的显示文本，长度不保证等于原文。

修改 `vendor/gpui` 后，先运行对应单测与根目录 `cargo check --locked --all-targets`，再手动启动应用检查旋转方向、圆形裁剪、毛玻璃层次与文本换行/拖选效果。
