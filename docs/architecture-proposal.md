# 架构决策

编号沿用原 ADR。Accepted 为 01、05、06、07、08、10、12、13。02、03、04、09、11、14 仍为 Proposed。

- **01、06、07**　桌面和手机共用 Rust 核，避免两套解密结果。macOS 只做可选窗口壳，编辑器按块挂载，避免超长文档常驻全部视图。[手机内存与耗时](spikes/s0-3-wasm-argon2.md)
- **02、14**　每个空间独占一个 Durable Object，避免共享目录成为路由依赖。对象存储的生命周期按前缀执行，详见 [R2 边界](cloudflare-cloud-architecture.md)。
- **03、04、05**　保留完整操作密文才能离线重建，删除通过独立密钥完成。[跨代恢复](sync-protocol.md)和[信封兼容性](data-structures.md)
- **08、09**　CLI 同时支持离线脚本和智能体。升级在进程外显式执行，避免常驻进程下载替换自身。[接口与升级](interface-contracts.md)
- **10**　[验证入口](eval-framework.md)和[选用确定性门禁的原因](../review/2026-11-24-first-principles-review.md)
- **11、12**　系统剪贴板的临时数据和笔记归档寿命不同。平台差异见 [macOS](spikes/s-clip-3-macos-pasteboard.md)、[Wayland](spikes/s-clip-4-hyprland-wayland.md)、[Windows](spikes/s-win-1-platform.md)。
- **13**　[插件权限边界](official-plugins-spec.md)和 [wasmi 调度陷阱](spikes/s-plugin-1-wasmi.md)

[GPUI 桌面客户端提案](gpui-desktop.md) 说明用原生工作台全量替代桌面 Web 的分阶段验证、安全边界与退场条件。当前默认入口保持不变。

## 尚未完成的环境验证

[真实边缘休眠 #35](https://github.com/gray0128/my-note/issues/35)、[Scriptable #49](https://github.com/gray0128/my-note/issues/49) 和 [Safari #50](https://github.com/gray0128/my-note/issues/50) 分别需要生产计费指标和 iPhone 样机。本地模拟不能替代这些证据。

- #35 在首台桌面接入后保持连接空闲，核对 ping/pong 和 DO Duration 指标。
- #49 对比 Scriptable 前台和快捷指令后台的运行时、内存终止、粘贴授权及桌面解密结果，图片上限仍待真机确定。
- #50 在主屏 PWA 实测大图编解码，验证慢网下异步图片粘贴授权，以及微信和备忘录收到的图像。
