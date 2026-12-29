# QuickAgent Cloud 与账号会议（Hub v2）

适用范围：可信内网 / OpenVPN。`--cloud` 在现有 HTTP 端口同时提供 Web、云端 Agent 和 Hub；正常桌面启动不对外开放 Hub，也不会主动注册。桌面只发起出站请求，**不需要设置 `QUICKAGENT_KERNEL_URL`**。如果已配置远程内核，导入草稿后仍将由该桌面当前连接的内核处理。

## 开始使用

在仓库根目录构建，先确保服务器的项目根目录存在且服务进程有写入权限。以下命令以 Linux 为例，替换地址和路径；不要将端口开放到公网。

```sh
npm --prefix frontend run build
cargo build --release --bin codex-workspace-mcp
./target/release/codex-workspace-mcp --cloud --bind 10.8.0.1:41201 --workspace /data/projects --web-dir ./frontend/dist
```

1. 在 VPN 内访问 `http://10.8.0.1:41201/agent/`。点击「选择工作区 → 选择文件夹 / 添加工作区…」。勾选「在服务器工作区下新建文件夹」后，填 `my-blog` 将创建 `/data/projects/my-blog`，不会覆盖已有目录；不勾选则仍为添加服务器已有目录。API 是 `POST /agent/workspaces`，新建时传 `{"create_directory":true,"path":"my-blog","title":"我的博客"}`。这不是桌面文件同步。
2. 更新 Cloud、Web 静态资源和桌面端后，从「Hub · 私聊与会议」进入。桌面端填写相同的服务器地址（例如 `http://10.8.0.1:41201`），不要把它填作内核地址。首次注册账号，其他设备直接登录同一账号。账号名限 1–32 个字母、数字、中文或 `._-`（ASCII 不区分大小写），密码 8–128 个字符。账号按 Hub 服务器区分，无需设备配对。
3. 点击「发起会议」或「创建会议」。将 12 位会议号或链接私下发给同事，也可以输入对方已注册的账号发送站内邀请。对方可在 Hub 中预览，或直接打开 Web 链接，登录后查看主持人。链接只能用于同一服务器。预览和拒绝都不会添加好友或加入群聊。
4. 点击「同意加入并加好友」后，双方会获得一个长期保留的私聊会话，并加入独立的会议群聊。其他参会者之间不会自动成为好友。多次接受或再次开会不会重复创建私聊。新成员只能看到加入后的群消息，成员可在会话中看到发送人。新版 iced 支持群聊和好友纯语音，网页仍为文字协作；不提供视频。
5. 每位主持人同时有一个有效会议号，30 分钟内可供多人使用。任何已登录且持有号码的人都可以主动同意加入，不另设主持人审批。站内邀请只是送达通知，不是准入名单；拒绝会移除该通知。主持人可「停止邀请」，号码随即失效；已加入的人及历史会话保留。后续再创建会议将使用新号码和新房间。
6. 在私聊或会议中发送文本或任务。收到任务后，点「放入 Agent 新会话草稿」，**检查内容、目标工作区和权限，再手动发送**。不会覆盖已有新会话草稿或附件。可引用主会话的 Agent 回复，检查后再发送。加入会议不会授权远程执行，也不会自动共享本地项目、模型、工具和记忆。

## 升级与边界

- 升级前停止旧 Cloud，备份配置目录（`GROW_CONFIG_DIR`）中的 `hub-v1.sqlite3` 和关联日志。保留原路径，首次启动在事务内迁移到 SQLite `user_version=3`；旧设备身份、双向联系人和消息序号保留，旧配对码失效。不要新旧服务混跑。回滚应恢复升级前备份。
- 旧身份在原浏览器来源或原桌面端选择「升级旧账号」，用原凭据一次性认领并设置账号和密码。不会根据相同昵称合并不同设备的旧历史；若有多个旧身份，按需各自认领为独立账号。原始凭据遗失无法仅凭设备名找回。未认领的旧联系人显示「待升级」。新的客户端应登录而不是再次注册。
- 密码用独立随机盐和 PBKDF2-HMAC-SHA256（600,000 轮）保存校验值。会话凭据仅在服务端存摘要，90 天过期。桌面保存在 `desktop_data_dir()/hub-session-v2.json`（Unix 0600），浏览器在当前来源 localStorage `qa.hub.v2.account`。退出仅撤销当前会话。请勿把密码、令牌或会议号写入日志。
- **账号只隔离 Hub 消息，不隔离 Cloud 原有的项目、Agent 或文件接口。** 请仅在可信内网或 VPN 内使用，跨不可信网络应使用 HTTPS。服务器保存明文聊天内容，无端到端加密；妥善保护配置目录和备份。不要把带有共享工作区的 Cloud 地址发送给无权使用该服务的人。

## Hub v2 客户端协议（含未来 App）

相对于同一服务器的 `/agent/hub/v2/`，不再使用 `/v1/pair` 或设备收件箱。`GET info` 返回 `{"version":2}`，除语音升级外其余均 POST JSON。除 `info`、`login`、`register` 外需 `Authorization: Bearer <token>`；`upgrade` 使用原 v1 令牌。`kind` 支持 `desktop`、`web`、`mobile`。手机应将令牌放入系统安全存储，不保存明文密码。

- `register`、`login`、`upgrade`：`{name,password,kind}` → `{id,name,token}`。`id` 是长期账号 ID，`token` 仅代表本次登录。`logout {}` 撤销当前令牌。
- `meetings {}` 创建或返回当前有效邀请；`meetings/preview {code}` 仅查看邀请。返回 `Meeting = {room_id,code,host,expires_at}`。号码按字符串处理，保留前导零。链接为 `<origin>/agent/#meeting=<code>`；客户端应验证来源，只展示预览，绝不自动接受。
- `meetings/invite {room_id,name}` 给指定账号发通知；`meetings/close {room_id}` 结束邀请。仅主持人可操作。`meetings/accept {room_id,code}` 返回 `{room_id}`；`meetings/decline` 使用相同请求体。无返回数据的成功操作返回 `{ok:true}`。
- `sync {after:0}` → `{rooms,invitations,active,messages,cursor,more}`。`active` 为本人有效的 Meeting 或 null；`invitations` 为收到的有效 Meeting 数组。`rooms[] = {id,kind,name,members,online}`，`direct` 是好友私聊，`meeting` 是会议群聊，`online` 用于私聊另一方在线提示（任一会话 30 秒内有活动）。
- `messages {room_id,client_id,kind,text}` → `{seq}`，常规 `kind` 为 `text` 或 `task`；扩展见下文，正文最长 16 KiB。每条消息生成独立 `client_id`（如 UUID），重试保持整份请求不变。同账号跨端共用幂等空间，编号内容冲突返回 409。仅成员可发送。
- `messages[] = {seq,room_id,from,sender,kind,text,created_at}`，`from` 是发送账号 ID，`sender` 是名称。按 `room_id` 分流，按账号与 Hub 隔离本地缓存。每页最多 100 条；更新 `after=cursor`，`more=true` 时继续拉取。游标是全局序号，允许跳号。即使没有消息也需更新房间和邀请。时间为 Unix 毫秒。建议前台短轮询，失败退避，重连补收。
- 业务错误返回非 2xx 和 `{error}`；401 重新登录，403 非成员，404 会议不可用或账号不存在，429 登录繁忙请退避。收到任务须在本端确认，不可直接映射为执行权限。

## 项目群和 Agent 成员（桌面端 / App 协议）

在会话列表中选择已有会议群。主持人可填写项目名称，点「设为项目群」。成员、消息和邀请保持不变，仍以 `room_id` 为稳定标识；名称仅作协作标签，不同步目录或自动切换工作区。为已有群改名无需重新邀请。网页旧客户端仍能查看正文，不提供这些扩展操作。

- `POST groups/project {room_id,name}` 仅群主可用。群名 1–60 字，不可填路径。`rooms[].project` 和邀请的 `project` 为群名或 null；`rooms[].host` 为本人是否是房主。`kind` 保持 `meeting` 以兼容旧客户端。
- `POST groups/agent {room_id,name}` 仅能管理当前账号在本群的一个 Agent；`name:""` 退出。重名冲突返回 409，旧名留给原账号，历史消息保留原署名。`rooms[].agents[] = {id,name,owner,account}`，分别为群内身份 ID、别名、所属账号 ID 和账号名。两项写入均返回 `{ok:true}`。
- 点击群内的 `@名称 · 所属账号` 或在消息开头输入 `@名称 空格 问题`。客户端发送 `messages` 时设置 `kind:"mention"` 和 `agent_id`，正文只含问题。不能跨群提及。消息全群可见，不是私密命令；只有当前 Agent 所属账号能从界面放入新会话草稿，仍须核对工作区并手动发送。入群不授予任何 Agent 远程执行权限。
- 所属账号完成工作后，返回原群，点击「引用主会话的 Agent 回复」，确认内容再发送。已添加本人 Agent 时使用 `kind:"agent"` 和 `agent_id`；服务端校验归属，不能用同事的 Agent 署名。这是本人转发而非模型签名。同步消息附带 `agent_id,agent_name,agent_owner`；无关联时为 null。不可仅凭正文里的 @ 标记或名字授权。

## 纯语音（桌面端 / App 协议）

私聊或群聊点「发起语音」，对方看到「语音中」后主动点「加入语音」。支持静音、取消静音和挂断。切换会话、关闭 Hub 或退出登录会挂断。请使用耳机，首次使用允许麦克风权限。Linux 需要 PulseAudio 或 PipeWire 的 PulseAudio 兼容服务。语音由同一 Hub 中继，建议仅在 OpenVPN 内或使用可信 HTTPS/WSS，反向代理须支持 WebSocket 升级。无视频、无录音、无自动接听、无端到端加密。

- `GET /agent/hub/v2/voice/{room_id}`，WebSocket Upgrade，使用同一会话 `Authorization: Bearer <token>` 请求头，不放在 URL。仅房间成员可加入，每房最多 8 个账号，同一账号同房限一条连接。`sync.rooms[].voice` 列出正在通话的账号名；未入会不得启动麦克风。
- 等待文本 `ready` 后才采集，其他首帧视为拒绝。二进制帧为 16 kHz 单声道 PCM S16LE，每 20 ms 正好 320 个采样即 640 字节，约 256 kbit/s 单方向。不发视频、JSON 或编码器文件头。静音时停止上行音频，继续处理 Ping/Pong。服务端按房混音，扣除本人音频，缓冲满丢弃，不写入聊天记录。关闭连接即退出；失联或登录失效会清退，重连需用户重新加入。

