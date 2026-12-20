use super::*;

pub(crate) fn builtin_plugin_metadata(
    plugin_id: &str,
    is_zh: bool,
) -> (
    Vec<PluginActionSpec>,
    Vec<PluginScenarioStep>,
    Vec<PluginOptionSpec>,
) {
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
                    languages: vec!["calc".into(), "markdown".into(), "text".into()],
                },
                PluginActionSpec {
                    slot: PluginSlot::Command,
                    action_id: "eval-table".to_string(),
                    title: if is_zh {
                        "计算结果表格".to_string()
                    } else {
                        "Evaluation Table".to_string()
                    },
                    languages: vec!["calc".into(), "markdown".into(), "text".into()],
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
            vec![
                PluginScenarioStep {
                    step_index: 0,
                    title: if is_zh {
                        "步骤 1：载入示例表达式块".to_string()
                    } else {
                        "Step 1: Load sample expression block".to_string()
                    },
                    description: if is_zh {
                        "创建或填充一段包含变量赋值的 calc 文本块，无需联网即可沙箱求值。".to_string()
                    } else {
                        "Insert or populate a calc block with variable assignments for offline sandboxed evaluation.".to_string()
                    },
                    sample_lang: "calc".to_string(),
                    sample_content:
                        "unit_price = 19.5\nqty = 4\nsubtotal = unit_price * qty\nsubtotal * 1.08".to_string(),
                    slot: PluginSlot::Inspector,
                    action_id: "eval-gutter".to_string(),
                },
                PluginScenarioStep {
                    step_index: 1,
                    title: if is_zh {
                        "步骤 2：执行只读/命令求值".to_string()
                    } else {
                        "Step 2: Run read-only / command evaluation".to_string()
                    },
                    description: if is_zh {
                        "调用 calc 沙箱插件的 eval-table 或 eval-gutter，生成精确小数结果。".to_string()
                    } else {
                        "Invoke calc plugin's eval-table or eval-gutter for exact decimal results."
                            .to_string()
                    },
                    sample_lang: "calc".to_string(),
                    sample_content:
                        "unit_price = 19.5\nqty = 4\nsubtotal = unit_price * qty\nsubtotal * 1.08".to_string(),
                    slot: PluginSlot::Command,
                    action_id: "eval-table".to_string(),
                },
                PluginScenarioStep {
                    step_index: 2,
                    title: if is_zh {
                        "步骤 3：审阅表格或复制行内注解".to_string()
                    } else {
                        "Step 3: Inspect table or copy inline pills".to_string()
                    },
                    description: if is_zh {
                        "查看下方表格视图或点击行侧胶囊直接复制计算数值。".to_string()
                    } else {
                        "Inspect the table view below or click any gutter pill to copy the computed value."
                            .to_string()
                    },
                    sample_lang: "calc".to_string(),
                    sample_content:
                        "unit_price = 19.5\nqty = 4\nsubtotal = unit_price * qty\nsubtotal * 1.08".to_string(),
                    slot: PluginSlot::Transform,
                    action_id: "eval-replace".to_string(),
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
            vec![
                PluginScenarioStep {
                    step_index: 0,
                    title: if is_zh {
                        "步骤 1：载入 JSON 样本".to_string()
                    } else {
                        "Step 1: Load JSON sample".to_string()
                    },
                    description: if is_zh {
                        "支持已解锁的保险库加密块，在独立隔离沙箱线程运行。".to_string()
                    } else {
                        "Supports unlocked Vault blocks inside an isolated sandbox thread.".to_string()
                    },
                    sample_lang: "json".to_string(),
                    sample_content: "{\"z_env\":\"prod\",\"a_service\":{\"port\":8443,\"tls\":true}}"
                        .to_string(),
                    slot: PluginSlot::Inspector,
                    action_id: "inspect-kv".to_string(),
                },
                PluginScenarioStep {
                    step_index: 1,
                    title: if is_zh {
                        "步骤 2：执行路径检视 / 排序".to_string()
                    } else {
                        "Step 2: Inspect paths / sort keys".to_string()
                    },
                    description: if is_zh {
                        "运行 inspect-kv 展开嵌套字段，或使用 canonical-json 规范化缩进。".to_string()
                    } else {
                        "Run inspect-kv to flatten nested fields or canonical-json to normalize indentation."
                            .to_string()
                    },
                    sample_lang: "json".to_string(),
                    sample_content: "{\"z_env\":\"prod\",\"a_service\":{\"port\":8443,\"tls\":true}}"
                        .to_string(),
                    slot: PluginSlot::Transform,
                    action_id: "canonical-json".to_string(),
                },
                PluginScenarioStep {
                    step_index: 2,
                    title: if is_zh {
                        "步骤 3：确认并应用输出".to_string()
                    } else {
                        "Step 3: Review and apply output".to_string()
                    },
                    description: if is_zh {
                        "点击“应用替换”回写规范化结果，或点击 KV 条目复制字段值。".to_string()
                    } else {
                        "Click Apply Replacement to update the block or click any KV entry to copy."
                            .to_string()
                    },
                    sample_lang: "json".to_string(),
                    sample_content: "{\"z_env\":\"prod\",\"a_service\":{\"port\":8443,\"tls\":true}}"
                        .to_string(),
                    slot: PluginSlot::Command,
                    action_id: "inspect-table".to_string(),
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
        "piclist" => {
            let sample_md = if is_zh {
                concat!(
                    "# WebGPU 渲染管线剪藏笔记\n\n",
                    "剪藏自技术博客的架构示意图（待转存至 PicList 图床）：\n\n",
                    "![帧图架构示意](https://images.unsplash.com/photo-1518770660439-4636190af475?auto=format&fit=crop&w=900&q=80 \"FrameGraph\")\n\n",
                    "富文本复制进来的 HTML 图片标签也会自动转换为标准 Markdown 语法：\n\n",
                    "<img src=\"https://images.unsplash.com/photo-1558494949-ef010cbdcc31?auto=format&fit=crop&w=900&q=80\" alt=\"机房拓扑快照\" width=\"640\" />\n\n",
                    "```markdown\n",
                    "![代码块中的示例链接绝不会被误改](https://example.com/do-not-touch.png)\n",
                    "```"
                )
            } else {
                concat!(
                    "# WebGPU Render Pipeline Clip Note\n\n",
                    "Architecture diagram clipped from a technical post (ready for PicList upload):\n\n",
                    "![FrameGraph Diagram](https://images.unsplash.com/photo-1518770660439-4636190af475?auto=format&fit=crop&w=900&q=80 \"FrameGraph\")\n\n",
                    "Rich-text HTML image tags are also normalized to standard Markdown syntax:\n\n",
                    "<img src=\"https://images.unsplash.com/photo-1558494949-ef010cbdcc31?auto=format&fit=crop&w=900&q=80\" alt=\"Rack Topology Snapshot\" width=\"640\" />\n\n",
                    "```markdown\n",
                    "![Links inside fenced code blocks are never modified](https://example.com/do-not-touch.png)\n",
                    "```"
                )
            };
            (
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
                    PluginScenarioStep {
                        step_index: 0,
                        title: if is_zh {
                            "步骤 1：盘点剪藏文章外链与 HTML 图片".to_string()
                        } else {
                            "Step 1: Inspect external Markdown & HTML images".to_string()
                        },
                        description: if is_zh {
                            "载入含外链 Markdown 图片、HTML <img> 与围栏代码块的剪藏样本，自动忽略代码块并列出待转存条目。".to_string()
                        } else {
                            "Load a sample note with Markdown images, HTML <img> tags, and fenced code blocks while safely ignoring code fences.".to_string()
                        },
                        sample_lang: "markdown".to_string(),
                        sample_content: sample_md.to_string(),
                        slot: PluginSlot::Inspector,
                        action_id: "inspect-images".to_string(),
                    },
                    PluginScenarioStep {
                        step_index: 1,
                        title: if is_zh {
                            "步骤 2：检测局域网 PicList 服务心跳".to_string()
                        } else {
                            "Step 2: Check PicList server heartbeat".to_string()
                        },
                        description: if is_zh {
                            "探测 http://192.168.31.254:36677/heartbeat 连通性与当前激活图床配置，也可直接在 Markdown 块按 Cmd/Ctrl+V 粘贴截图直传。".to_string()
                        } else {
                            "Probe http://192.168.31.254:36677/heartbeat connectivity and active image host profile, or paste screenshots via Cmd/Ctrl+V in Markdown blocks.".to_string()
                        },
                        sample_lang: "markdown".to_string(),
                        sample_content: sample_md.to_string(),
                        slot: PluginSlot::Command,
                        action_id: "check-health".to_string(),
                    },
                    PluginScenarioStep {
                        step_index: 2,
                        title: if is_zh {
                            "步骤 3：一键下载外链并转存至 PicList".to_string()
                        } else {
                            "Step 3: Localize external images to PicList".to_string()
                        },
                        description: if is_zh {
                            "执行防盗链下载、位图魔数校验（禁 SVG）、SHA-256 去重上传与链接替换，并在预览中通过白名单代理安全内联展示（本地零备份）。".to_string()
                        } else {
                            "Download images, verify raster magic bytes (SVG blocked), upload to PicList with SHA-256 dedup, and preview via allowlisted proxy (zero local backups).".to_string()
                        },
                        sample_lang: "markdown".to_string(),
                        sample_content: sample_md.to_string(),
                        slot: PluginSlot::Transform,
                        action_id: "localize-images".to_string(),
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
                            "PicList HTTP Server 上传地址，默认 http://192.168.31.254:36677/upload。"
                                .to_string()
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
            )
        }
        "quick-excerpt" => {
            let sample_code = "    def greet(name: str) -> str:\n        return f\"hello {name}\"\n";
            (
                vec![PluginActionSpec {
                    slot: PluginSlot::Command,
                    action_id: "add-to-default-buffer".to_string(),
                    title: if is_zh {
                        "将选区或当前块加入默认笔记本".to_string()
                    } else {
                        "Add Selection or Block to Default Buffer".to_string()
                    },
                    languages: vec![],
                }],
                vec![PluginScenarioStep {
                    step_index: 0,
                    title: if is_zh {
                        "步骤 1：摘录缩进代码片段至默认笔记本".to_string()
                    } else {
                        "Step 1: Excerpt indented snippet to default buffer".to_string()
                    },
                    description: if is_zh {
                        "自动剥离公共前导缩进、推断语言标签，并将摘录追加至 default_buffer（默认 inbox）。"
                            .to_string()
                    } else {
                        "Strip common leading indentation, infer the language tag, and append to default_buffer (defaults to inbox).".to_string()
                    },
                    sample_lang: "text".to_string(),
                    sample_content: sample_code.to_string(),
                    slot: PluginSlot::Command,
                    action_id: "add-to-default-buffer".to_string(),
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
            )
        }
        other => super::builtins_ext::builtin_plugin_metadata_ext(other, is_zh),
    }
}
