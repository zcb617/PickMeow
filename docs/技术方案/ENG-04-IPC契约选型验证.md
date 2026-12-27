# 桌面命令与前后端契约检查

桌面端通过 Tauri 让前端调用 Rust 命令。参数和返回值以 Rust 声明为准，生成 TypeScript 绑定，业务代码只调用 [src/api](../../desktop/src/api/) 封装。接口名相同不代表序列化行为、进度事件或错误处理一致。

## 从注册到调用

1. 在 [命令实现](../../desktop/src-tauri/src/commands/mod.rs) 调用业务服务，用 [DTO](../../social-dto/src/contracts/) 显式投影允许传输的数据。字段类型、可空性、时间单位和整数精度遵守[执行标准](../技术规范/桌面程序DTO执行标准.md)。
2. [注册入口](../../desktop/src-tauri/src/main.rs) 的 `ipc_registry!` 统一驱动运行时和测试。完整列表见[生成清单](../../desktop/src/api/generated/registry.json)：`typed` 是生成组，`raw` 标明直接返回字节的命令，不能当作另一组命令重复计数。`legacy` 必须为空。
3. 在 `desktop/` 执行 `npm run generate:ipc`，同步提交[生成绑定](../../desktop/src/api/generated/commands.ts)及清单，不手改生成物。
4. 执行 `npm run check:ipc`，再运行 `npm run check`。前者检查生成物、注册、调用与契约测试，后者还覆盖前端类型和完整工程检查。生成物差异应回到接口定义排查，不能只改调用方。

## 返回值和错误

- JSON 命令用 [CommandResult](../../social-dto/src/contracts/response.rs)。成功和业务拒绝均有 `code`、`message`、`data`、`extendData`；业务成功码为 200。拒绝时 `data` 为 null。
- [unwrapResponse](../../desktop/src/api/response.ts) 区分普通值、允许空值和无返回数据。参数绑定等发生在命令执行前的错误按原拒绝传播，不伪装成业务错误。
- 截图、封面等原始响应独立校验字节类型。进度通过通道传递，事件的顺序、结束条件、重订阅行为必须另测，不能只检查最终响应。

## 批次接口示例

| 命令 | 服务行为 | 回归检查 |
| --- | --- | --- |
| `batch_details` | `history::details` 按批次 ID 读取尝试，按序号排序，无记录返回空列表 | `partial` 是缺件文章篇数，`missing_items` 是缺失媒体项数。旧记录未知项数时返回 `null`，不能省略或写零。只传截图张数，不传路径 |
| `batch_screenshot` | `history::screenshot` 只读，提交 ID、序号和图片索引。Rust 发送原始字节，前端从 `unknown` 验证为 `ArrayBuffer` | 区分正常字节、零长度字节、非二进制及无此截图的拒绝；不把数字数组强转成字节。序号和索引非负 |
| `watch_batch` | `Batch::watch` 通过 `Channel` 先回放保留的进度，再转发新事件。新订阅替换旧订阅，断开不取消采集 | 服务事件保留原 `type` 和载荷。转换异常单独发 `progresserror`，前端提示并刷新历史，不冒充任务完成或终止 |

[历史 Service](../../social-service/src/services/archive/online/history.rs) 按每个作者最后一次结果统计成功、失败和跳过人数，不把中途重试当最终失败。运行中、已中断、已终止优先于两项统计。已结束时：

- `discoveryStatus` 表示新文采集。失败人数等于全部作者且非零为全部失败，其他有失败为部分失败。无失败时区分有跳过、全部成功。后续补救不修改原结果。
- `overallStatus` 表示整轮，未复查时沿用新文采集结果；有复查阶段时，作者或互动有失败且至少一项成功为部分失败，无一成功为全部失败。无失败时任一阶段有跳过则为有跳过。例：一位作者成功、唯一的互动复查失败，新文采集全部成功，整轮部分失败。

## 定位检查失败

| 现象 | 对照位置 |
| --- | --- |
| 注册遗漏、生成文件过期 | [检查入口](../../desktop/scripts/ipc/run.mjs)、[生成清单](../../desktop/src/api/generated/registry.json) |
| JSON 成功或拒绝结构不一致 | [序列化测试](../../desktop/src-tauri/src/ipc_tests/response.rs)、[前端解包测试](../../desktop/scripts/ipc/response.test.mjs) |
| 业务字段、事件顺序或字节类型变化 | [命令测试](../../desktop/src-tauri/src/ipc_tests/)、[前端调用测试](../../desktop/scripts/ipc/contract.test.mjs)、[编译期类型样例](../../desktop/scripts/ipc/batch.types.ts) |
