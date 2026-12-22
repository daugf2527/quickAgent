# 标准检索插件

对接 rag-go 的只读 Rust 库和一次性 JSON 命令。可把整个目录复制到其他 Rust 工程或独立构建。QuickAgent 调用同一个库函数。工具定义见 [tool.json](tool.json)，模型只生成检索参数，服务地址和授权范围由宿主提供。

从当前工作区构建可执行文件用 `cargo build -p standard-retrieval --locked`。在其他 Agent 的工具注册处使用 `standard-retrieval --schema` 导出函数定义。每次调用将一个 JSON 对象写入标准输入并关闭输入，成功时标准输出为一个 JSON 对象，失败时退出码非零并在标准错误说明原因。

```bash
export RAG_V2_BASE_URL=http://127.0.0.1:8082
export STANDARD_LIBRARIES='["用户获准使用的库名"]'
standard-retrieval <<'JSON'
{"action":"libraries"}
JSON
```

宿主设置自己的 API 授权，沿用 RAG_V2_API_KEY 和 KG_PLUGIN_TOKEN。CLI 必须设置授权库 JSON 数组。库函数按服务返回的库列表校验，配置授权库时进一步取交集。多租户服务由宿主按用户分配独立服务身份和作用域，不能把共享进程的环境变量用作会话级权限。禁止向模型开放环境、任意命令或服务地址参数。

| action | 使用方式 | 结果 |
|---|---|---|
| libraries | 查看允许访问的库 | 库名 |
| catalog | selected_libraries，message 传连续的书名片段、企业代号、发布机构或编号，year 可选。offset 翻页。唯一候选可传 cover=true | 文档台账、发布机构字段（有则返回）、封面附近前两段。仅用于辨认文献。 |
| standard | selected_libraries，message 传完整编号含年份或唯一书名，terms 填各子问的关键词、条款，aliases 传同义词。可传 doc_ids、project_id 和 domain，限定范围时提供完整编号。 | standard_check 记录版次、状态、缺词、回查失败数量和请求流水。reference_edges 仅返回经过文档和原文核对的查阅片段。 |
| explore | selected_libraries、engine、message，图片可附 image_base64 | leads 只供找线索。图谱类每次一个库。按日期或状态筛选使用支持这些参数的 rag 或 image。 |

五种 engine 可选 rag、graph、code_kg、lightrag、image。code_kg 通过实体检索接口获取结果。lightrag 的 mode 可选 local、global、hybrid、mix、naive。无法应用的过滤条件会报错，保持原范围改用兼容路径。图像支持文本搜图、图搜图和图文混合。

给模型的调用原则

1. 先了解授权库。根据问题选用查台账、查指定版本原文、探索关联或图像。缺少明确版次或遇到多候选时，核对标题、年号和发布单位。台账缺企业名时核对封面，不能从代号猜企业全称。
2. 每个版本单独查，按条件、例外、图表和脚注拆分检索词。原文不足时查同义词、上下文或换引擎。用户提出的库、日期、文档和项目限制始终保留。不要重复同一无结果请求。
3. 每个结论注明原文条款和片段号。线索、摘要和台账不直接支持条文结论。未核实的版本仅供查阅，不允许自动签审。缺失词描述字面覆盖，模型仍须审核语义和上下文。

资源限制由宿主设置。STANDARD_MAX_TERMS 默认 32，STANDARD_MAX_PASSAGES 默认 20，STANDARD_TIMEOUT_SECONDS 默认 60，STANDARD_CATALOG_PAGE 默认 20。单次查阅按条件数量分配候选和时间，受后端每次最多 16 段和 100 份文档约束。进一步补查由模型根据返回证据决定。单独使用 CLI 的宿主负责最终答案审核，QuickAgent 的交付拦截器未打包进 CLI。
