use super::*;

pub(crate) fn builtin_plugin_metadata(
    plugin_id: &str,
    is_zh: bool,
) -> (Vec<PluginActionSpec>, Vec<PluginOptionSpec>) {
    match plugin_id {
        "calc" => (
            vec![
                PluginActionSpec {
                    slot: PluginSlot::Inspector,
                    action_id: "eval-gutter".to_string(),
                    title: if is_zh {
                        "行内公式求值注解".to_string()
                    } else {
                        "Inline Formula Annotations".to_string()
                    },
                    languages: vec!["calc".into(), "markdown".into(), "md".into(), "text".into()],
                },
                PluginActionSpec {
                    slot: PluginSlot::Command,
                    action_id: "eval-table".to_string(),
                    title: if is_zh {
                        "计算结果表格".to_string()
                    } else {
                        "Evaluation Table".to_string()
                    },
                    languages: vec!["calc".into(), "markdown".into(), "md".into(), "text".into()],
                },
                PluginActionSpec {
                    slot: PluginSlot::Command,
                    action_id: "eval-replace".to_string(),
                    title: if is_zh {
                        "行尾追加求值结果".to_string()
                    } else {
                        "Append Inline Math Results".to_string()
                    },
                    languages: vec!["calc".into(), "markdown".into(), "md".into(), "text".into()],
                },
                PluginActionSpec {
                    slot: PluginSlot::Transform,
                    action_id: "eval-replace".to_string(),
                    title: if is_zh {
                        "原位替换求值结果".to_string()
                    } else {
                        "Replace with Evaluated Results".to_string()
                    },
                    languages: vec!["calc".into()],
                },
            ],
            vec![PluginOptionSpec {
                key: "precision".to_string(),
                label: if is_zh {
                    "小数精度".to_string()
                } else {
                    "Decimal Precision".to_string()
                },
                description: Some(if is_zh {
                    "最大保留小数位数（0..=8）".to_string()
                } else {
                    "Maximum decimal places (0..=8)".to_string()
                }),
                kind: PluginOptionKind::Number,
                required: false,
                default_value: Some(serde_json::json!(8)),
            }],
        ),
        "json-inspect" => (
            vec![
                PluginActionSpec {
                    slot: PluginSlot::Inspector,
                    action_id: "inspect-kv".to_string(),
                    title: if is_zh {
                        "扁平路径 KV 检视".to_string()
                    } else {
                        "Flat Path KV Inspector".to_string()
                    },
                    languages: vec!["json".into(), "jsonl".into()],
                },
                PluginActionSpec {
                    slot: PluginSlot::Command,
                    action_id: "inspect-table".to_string(),
                    title: if is_zh {
                        "JSON 记录表格视图".to_string()
                    } else {
                        "JSON Records Table".to_string()
                    },
                    languages: vec!["json".into(), "jsonl".into()],
                },
                PluginActionSpec {
                    slot: PluginSlot::Transform,
                    action_id: "canonical-json".to_string(),
                    title: if is_zh {
                        "按键名排序规范化".to_string()
                    } else {
                        "Canonical Key-Sorted JSON".to_string()
                    },
                    languages: vec!["json".into(), "jsonl".into()],
                },
            ],
            vec![PluginOptionSpec {
                key: "indent".to_string(),
                label: if is_zh {
                    "缩进空格数".to_string()
                } else {
                    "Indent Spaces".to_string()
                },
                description: Some(if is_zh {
                    "0 表示紧凑单行，默认 2".to_string()
                } else {
                    "0 for compact single-line output, default 2".to_string()
                }),
                kind: PluginOptionKind::Number,
                required: false,
                default_value: Some(serde_json::json!(2)),
            }],
        ),
        "piclist" => (
            vec![
                PluginActionSpec {
                    slot: PluginSlot::Inspector,
                    action_id: "inspect-images".to_string(),
                    title: if is_zh {
                        "盘点文章图片外链与转存状态".to_string()
                    } else {
                        "Inspect Markdown Article Image Links".to_string()
                    },
                    languages: vec!["markdown".into(), "md".into()],
                },
                PluginActionSpec {
                    slot: PluginSlot::Command,
                    action_id: "check-health".to_string(),
                    title: if is_zh {
                        "检测 PicList 服务心跳与图床配置".to_string()
                    } else {
                        "Check PicList Server Heartbeat & Config".to_string()
                    },
                    languages: vec![],
                },
                PluginActionSpec {
                    slot: PluginSlot::Transform,
                    action_id: "localize-images".to_string(),
                    title: if is_zh {
                        "下载并上传文章外链图片至 PicList".to_string()
                    } else {
                        "Download & Upload External Images to PicList".to_string()
                    },
                    languages: vec!["markdown".into(), "md".into()],
                },
                PluginActionSpec {
                    slot: PluginSlot::Command,
                    action_id: "localize-images".to_string(),
                    title: if is_zh {
                        "下载并上传文章外链图片至 PicList（命令）".to_string()
                    } else {
                        "Localize External Images to PicList (Command)".to_string()
                    },
                    languages: vec!["markdown".into(), "md".into()],
                },
            ],
            vec![
                PluginOptionSpec {
                    key: "endpoint".to_string(),
                    label: if is_zh {
                        "PicList 上传接口地址".to_string()
                    } else {
                        "PicList Upload Endpoint".to_string()
                    },
                    description: Some(if is_zh {
                        "PicList HTTP Server 上传地址，默认 http://192.168.31.254:36677/upload。".to_string()
                    } else {
                        "PicList HTTP Server upload URL (default: http://192.168.31.254:36677/upload)."
                            .to_string()
                    }),
                    kind: PluginOptionKind::String,
                    required: false,
                    default_value: Some(serde_json::json!("http://192.168.31.254:36677/upload")),
                },
                PluginOptionSpec {
                    key: "server_key".to_string(),
                    label: if is_zh {
                        "PicList 鉴权密钥".to_string()
                    } else {
                        "PicList Server Key".to_string()
                    },
                    description: Some(if is_zh {
                        "仅在 PicList 开启 Server Key 鉴权时填写（对应 ?key=...），仅加密存于系统凭据库。"
                            .to_string()
                    } else {
                        "Only needed if your PicList server enables Server Key auth (?key=...), stored in the OS credential vault."
                                .to_string()
                    }),
                    kind: PluginOptionKind::Secret,
                    required: false,
                    default_value: None,
                },
                PluginOptionSpec {
                    key: "picbed".to_string(),
                    label: if is_zh {
                        "指定图床类型（picbed）".to_string()
                    } else {
                        "Target PicBed Type (picbed)".to_string()
                    },
                    description: Some(if is_zh {
                        "留空即使用 PicList 当前默认图床；仅在需临时覆盖图床类型时填写（如 s3、alist、github、smms、qiniu、webdav）。"
                                .to_string()
                    } else {
                        "Leave blank to use PicList's active default uploader. Set only to override ?picbed= (e.g. s3, alist, github, smms, qiniu, webdav)."
                                .to_string()
                    }),
                    kind: PluginOptionKind::String,
                    required: false,
                    default_value: Some(serde_json::json!("")),
                },
                PluginOptionSpec {
                    key: "config_name".to_string(),
                    label: if is_zh {
                        "图床配置方案名（configName）".to_string()
                    } else {
                        "PicBed Config Profile (configName)".to_string()
                    },
                    description: Some(if is_zh {
                        "留空即使用默认配置方案；仅在 PicList 为同一图床配置了多个方案名时填写对应名称（?configName=...）。"
                                .to_string()
                    } else {
                        "Leave blank for the default profile. Set only when targeting a named PicList profile (?configName=...)."
                                .to_string()
                    }),
                    kind: PluginOptionKind::String,
                    required: false,
                    default_value: Some(serde_json::json!("")),
                },
                PluginOptionSpec {
                    key: "auto_upload_paste".to_string(),
                    label: if is_zh {
                        "粘贴与拖拽图片自动上传".to_string()
                    } else {
                        "Auto-Upload Pasted & Dropped Images".to_string()
                    },
                    description: Some(if is_zh {
                        "仅在未锁定的 Markdown（markdown/md）块生效：支持 Cmd/Ctrl+V 粘贴截图/复制的图片/图片文件，或拖入 PNG/JPEG/WebP/GIF 直传 PicList（本地零备份，禁 SVG）。"
                                .to_string()
                    } else {
                        "Works in unlocked Markdown (markdown/md) blocks: press Cmd/Ctrl+V with screenshots, images, or image files, or drop PNG/JPEG/WebP/GIF to upload directly with zero local backups (SVG blocked)."
                                .to_string()
                    }),
                    kind: PluginOptionKind::Boolean,
                    required: false,
                    default_value: Some(serde_json::json!(true)),
                },
                PluginOptionSpec {
                    key: "trusted_image_hosts".to_string(),
                    label: if is_zh {
                        "可信图片内联展示域名白名单".to_string()
                    } else {
                        "Trusted Image Hosts".to_string()
                    },
                    description: Some(if is_zh {
                        "通过本插件上传成功后会自动记录图床域名；仅需为历史笔记中已有的外链图床手动补充（逗号分隔，支持 *.example.com）。"
                                .to_string()
                    } else {
                        "Uploaded CDN hosts are auto-recorded. Add legacy CDN domains here (comma-separated, supports *.example.com) for inline preview."
                                .to_string()
                    }),
                    kind: PluginOptionKind::String,
                    required: false,
                    default_value: Some(serde_json::json!("")),
                },
                PluginOptionSpec {
                    key: "skip_domains".to_string(),
                    label: if is_zh {
                        "转存跳过域名列表".to_string()
                    } else {
                        "Skip Domains During Localization".to_string()
                    },
                    description: Some(if is_zh {
                        "执行「文章外链图片转存」时跳过的外部域名（逗号分隔）。".to_string()
                    } else {
                        "Comma-separated external domains skipped during batch article localization."
                            .to_string()
                    }),
                    kind: PluginOptionKind::String,
                    required: false,
                    default_value: Some(serde_json::json!("")),
                },
                PluginOptionSpec {
                    key: "download_timeout_sec".to_string(),
                    label: if is_zh {
                        "单图下载/上传超时（秒）".to_string()
                    } else {
                        "HTTP Timeout (Seconds)".to_string()
                    },
                    description: Some(if is_zh {
                        "单张图片下载与上传超时秒数，范围 2-25，默认 15。".to_string()
                    } else {
                        "Per-image download and upload timeout in seconds (range 2-25, default 15)."
                            .to_string()
                    }),
                    kind: PluginOptionKind::Number,
                    required: false,
                    default_value: Some(serde_json::json!(15)),
                },
                PluginOptionSpec {
                    key: "max_images_per_run".to_string(),
                    label: if is_zh {
                        "单次批量转存上限".to_string()
                    } else {
                        "Max Images Per Localization Run".to_string()
                    },
                    description: Some(if is_zh {
                        "单次批量转存最多处理的去重外链图片数，范围 1-50，默认 20。".to_string()
                    } else {
                        "Maximum unique external images localized per run (range 1-50, default 20)."
                            .to_string()
                    }),
                    kind: PluginOptionKind::Number,
                    required: false,
                    default_value: Some(serde_json::json!(20)),
                },
                PluginOptionSpec {
                    key: "allow_private_download".to_string(),
                    label: if is_zh {
                        "允许从内网地址下载文章原图".to_string()
                    } else {
                        "Allow Private Network Image Downloads".to_string()
                    },
                    description: Some(if is_zh {
                        "默认关闭以防御内网探测；仅在批量转存局域网/本机图片源时开启。".to_string()
                    } else {
                        "Disabled by default for SSRF protection; enable only when localizing images hosted on private LAN addresses."
                                .to_string()
                    }),
                    kind: PluginOptionKind::Boolean,
                    required: false,
                    default_value: Some(serde_json::json!(false)),
                },
            ],
        ),
        "quick-excerpt" => (
            vec![PluginActionSpec {
                slot: PluginSlot::Command,
                action_id: "add-to-default-buffer".to_string(),
                title: if is_zh {
                    "摘录选中内容或片段至默认笔记本".to_string()
                } else {
                    "Excerpt Selection or Snippet to Default Notebook".to_string()
                },
                languages: vec![],
            }],
            vec![
                PluginOptionSpec {
                    key: "default_buffer".to_string(),
                    label: if is_zh {
                        "默认目标笔记本".to_string()
                    } else {
                        "Default Target Buffer".to_string()
                    },
                    description: Some(if is_zh {
                        "目标笔记本名称（1-64 个可打印字符，禁止控制字符且不得以 '-' 开头，默认 inbox）。"
                            .to_string()
                    } else {
                        "Target notebook name (1-64 printable chars, no control chars, must not start with '-', defaults to inbox).".to_string()
                    }),
                    kind: PluginOptionKind::String,
                    required: false,
                    default_value: Some(serde_json::json!("inbox")),
                },
                PluginOptionSpec {
                    key: "dedent_code".to_string(),
                    label: if is_zh {
                        "自动去除公共前导缩进".to_string()
                    } else {
                        "Dedent Code".to_string()
                    },
                    description: Some(if is_zh {
                        "剥离提取代码片段或统一缩进摘录中的公共前导空白。".to_string()
                    } else {
                        "Strip common leading indentation from extracted code snippets or uniformly indented excerpts.".to_string()
                    }),
                    kind: PluginOptionKind::Boolean,
                    required: false,
                    default_value: Some(serde_json::json!(true)),
                },
                PluginOptionSpec {
                    key: "detect_lang".to_string(),
                    label: if is_zh {
                        "自动识别语言标签".to_string()
                    } else {
                        "Detect Language".to_string()
                    },
                    description: Some(if is_zh {
                        "当源语言为通用文本时，自动根据围栏标记或代码特征推断语言。".to_string()
                    } else {
                        "Infer language from fenced blocks or code heuristics when source language is generic.".to_string()
                    }),
                    kind: PluginOptionKind::Boolean,
                    required: false,
                    default_value: Some(serde_json::json!(true)),
                },
                PluginOptionSpec {
                    key: "wrap_as_quote".to_string(),
                    label: if is_zh {
                        "正文包装为引用块".to_string()
                    } else {
                        "Wrap Prose as Quote".to_string()
                    },
                    description: Some(if is_zh {
                        "将 Markdown 或纯文本摘录格式化为引用块，并在来源不同时附带来源笔记本页脚。"
                            .to_string()
                    } else {
                        "Format markdown or plain-text excerpts as Markdown blockquotes with an optional source buffer footer.".to_string()
                    }),
                    kind: PluginOptionKind::Boolean,
                    required: false,
                    default_value: Some(serde_json::json!(false)),
                },
            ],
        ),
        other => super::builtins_ext::builtin_plugin_metadata_ext(other, is_zh),
    }
}
