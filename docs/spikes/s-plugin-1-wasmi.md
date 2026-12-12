# wasmi 调度

## 3.1 原生宿主与浏览器

原生宿主在 thin LTO 下使用 wasmi 2.0.3 默认调度时曾栈溢出，故保留 `portable-dispatch`。浏览器编译前要检查模块结构，不能仅依赖原生宿主验收。[双宿主探针](../../spikes/s-plugin-1-wasmi/)
