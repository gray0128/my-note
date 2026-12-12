# iPhone 上的 Argon2id

2026-11-25，iOS 18.7 主屏 PWA 实测，参数 (65536, 3, 1) 耗时 4812 ms [已测]，(32768, 2, 1) 中位数 1553 ms [已测]。Linux WebKit 明显低估等待时间，因此采用后者。[复现实验](../../spikes/s0-3-wasm-argon2/)
