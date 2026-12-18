# D80 trace: driver attachments, ACP use and native host modules

T3 Code source pin `81493efb71` (2026-10-15). Paths are relative to the T3 repository root.
This file records the pinned operation, its handler and its wire schema for the three trace items of IP-0.9
(Agent Code plan 21b-3 "Other open work", 21b-4 "Other open work").
The manifest rows ([d80-manifest.tsv](d80-manifest.tsv)) point here in their `note` column.

Read each line again at a pin refresh. A line that says "not found" was searched for and is absent at the pin.

## 1. Driver attachments

All drivers append the attachment paths on disk to the message text
(`packages/provider-core/src/server/attachmentPrompt.ts`, `providerMessageTextWithAttachmentPaths`).
`isProviderNativeImageAttachment` selects the images a driver can take inline.

| Case | File | Symbol | Wire shape |
|---|---|---|---|
| `ADP-claude-attach` | `apps/server/src/orchestration-v2/Adapters/ClaudeAdapterV2.ts` | `makeClaudeUserMessageWithAttachments` | SDK user message, content `{type:"image", source:{type:"base64", media_type, data}}` and `{type:"text", text}`. Images only: gif, jpeg, png, webp. Files go as path text. |
| `ADP-codex-attach` | `apps/server/src/orchestration-v2/Adapters/CodexAdapterV2.ts` | `resolveCodexAttachment`, `toCodexInput` | `turn/start` and `turn/steer` input items `{type:"text", text}` and `{type:"image", url:"data:<mime>;base64,…"}`. T3 does not send `localImage`. |
| `ADP-cursor-attach` | `packages/provider-cursor/src/server/adapter.ts` | turn builder | SDK `agent.session.send({text, images:[{data, mimeType}]})`, base64 `data`. |
| `ADP-opencode-attach` | `packages/provider-opencode/src/server/OpenCodeRuntime.ts` | `toOpenCodeFileParts` | `{type:"file", mime, filename, url:"file://…"}`. png, jpeg, gif, webp, text/plain, application/pdf; at most 20 MB. The v2 adapter (`v2/adapter.ts`, `promptText`) sends path text only. |
| `ADP-grok-attach` | `packages/provider-grok/src/server/adapter.ts` | ACP flavor, `supportsImagePrompts: true` | The ACP image block (next row but one). |
| `ADP-pi-attach` | `packages/provider-pi/src/server/adapter.ts` | `resolvePromptPayload` | `{type:"prompt", message, images:[{type:"image", data, mimeType}]}`. Other files become text `[Attachment saved at <path>]`. |
| `ADP-acp-attach` | `packages/provider-acp/src/server/adapter.ts` | turn prompt builder | `session/prompt` block `{type:"image", data, mimeType}`. Fails when the agent has no `promptCapabilities.image`. No `resource_link`. The registry adapter (`provider-acp-registry`) reuses it. |
| `ADP-muse-attach` | `packages/provider-muse/src/server/adapter.ts` | `prompt` helper | `turn/start` and `turn/steer` items `{type:"text", text}` and `{type:"image", base64Data, mediaType}`. |

MR Moqui rule for every row: attachments are read under the live grant from a path outside the work root
(plan 21 §10.5). The driver gets the same block shape. The fixture checks the shape and the path refusal.

## 2. ACP use

Wire names are in `packages/effect-acp/src/_generated/meta.gen.ts` and `packages/effect-acp/src/rpc.ts`.
Client calls are in `packages/provider-acp/src/server/AcpSessionRuntime.ts`; agent requests are handled in
`packages/provider-acp/src/server/adapter.ts`.

| Method | Direction | Handler | Cases |
|---|---|---|---|
| `initialize` | client → agent | `acp.agent.initialize` | `ADP-acp-start`, `ADP-grok-start` |
| `authenticate` | client → agent | `acp.agent.authenticate` | `ADP-acp-auth`, `ADP-acp-credential` |
| `session/new` | client → agent | `acp.agent.createSession` | `ADP-acp-start`, `ADP-grok-start` |
| `session/load`, `session/resume` | client → agent | `loadSession`, `resumeSession` | `ADP-acp-resume`, `ADP-grok-resume` |
| `session/fork`, `session/list`, `session/close`, `session/delete` | client → agent | `forkSession`, `listSessions`, `closeSession`, `deleteSession` | `ADP-acp-rollback`, `ADP-grok-rollback` |
| `providers/list`, `providers/set`, `providers/disable` | client → agent | `listProviders`, `setProvider`, `disableProvider` | `ADP-acp-models` |
| `logout` (v1), `auth/logout` (v2) | client → agent | `acp.agent.logout` | `ADP-acp-credential` |
| `session/prompt` | client → agent | `acp.agent.prompt` | `ADP-acp-start`, `ADP-acp-steer`, `ADP-acp-attach` |
| `session/cancel` | client → agent | `acp.agent.cancel` | `ADP-acp-interrupt`, `ADP-grok-interrupt` |
| `session/set_mode`, `session/set_model`, `session/set_config_option` | client → agent | `setSessionMode`, `setSessionModel`, `setSessionConfigOption` | `ADP-acp-models` |
| `session/request_permission` | agent → client | `handleRequestPermission`; policy in `clientPolicy.ts` | `ADP-acp-approval`, `ADP-grok-approval` |
| `session/update` | agent → client | `handleSessionUpdate` | all ACP event cases |
| `fs/read_text_file`, `fs/write_text_file` | agent → client | `handleReadTextFile`, `handleWriteTextFile` (only when the flavor sets `clientFileSystem`) | Runner to `code-exec` (21b-3 §1) |
| `terminal/create`, `terminal/output`, `terminal/wait_for_exit`, `terminal/kill`, `terminal/release` | agent → client | `clientTerminals.ts` | Runner to `code-exec` (21b-3 §1) |
| `mcp/connect`, `mcp/message`, `mcp/disconnect` | agent → client | `handleMcpConnect`, `handleMcpMessage`, `handleMcpDisconnect`; bridge `mcpOverAcpBridge.ts` | `ADP-acp-mcp`, `ADP-grok-mcp` |
| `elicitation/create` | agent → client | `handleElicitation`; also `provider-acp-registry/src/server/auth.ts` | `ADP-acp-auth`, `ADP-acp-approval` |
| `elicitation/complete` | agent → client | declared only; no registration found | none |
| `_x.ai/session/update`, `x.ai/session_notification`, `x.ai/task_backgrounded`, `x.ai/task_completed` (and `_` aliases) | agent → client | `provider-grok/src/server/xaiAcpExtension.ts`, `handleExtNotification` | `ADP-grok-*` events |

Codex MCP methods (`apps/server/src/orchestration-v2/Adapters/CodexAdapterV2.ts`):

| Method | Direction | Cases |
|---|---|---|
| `mcpServerStatus/list`, `mcpServer/tool/call`, `mcpServer/resource/read` | client → server | `ADP-codex-mcp` |
| `mcpServer/elicitation/request` | server → client (`client.handleServerRequest`) | `ADP-codex-approval` |
| `mcpServer/oauth/login`, `mcpServer/oauthLogin/completed`, `mcpServer/startupStatus/updated`, `mcpServer/event/stream/notification` | generated only; no handler at the pin | none |

## 3. Native host modules

No N-API addon exists at the pin. Each native module is a C library or a separate binary.

| Module | Interface | Caller | Cases |
|---|---|---|---|
| `native/libghostty-vt` | C ABI (`ghostty_terminal_*`, `ghostty_key_encoder_*`, `ghostty_kitty_graphics_*`, `ghostty_formatter_*`) | WASM build `apps/web/scripts/build-libghostty-wasm.sh`, loaded in `apps/web/src/terminal/ghostty/runtime.ts`; Android `.so` from `apps/mobile/modules/t3-terminal/scripts/build-libghostty-android.sh` | `HOST-terminal`, `DL-thread-terminal` |
| `native/resource-monitor` (`t3-resource-monitor`) | stdin JSON commands `configure`, `setExternalProcesses`, `setSampleInterval`, `setStreaming`, `sampleNow`, `processTable`, `readHistory`, `shutdown`; stdout events `hello`, `snapshot`, `processTable`, `history`, `error` | `apps/server/src/resourceTelemetry/ResourceMonitorBinary.ts`, `NativeTelemetryClient.ts`, `terminal/Manager.ts`; desktop path in `apps/desktop/src/backend/DesktopBackendConfiguration.ts` | `HOST-resource-monitor` |
| `native/browser-secret` | argv `[application]`; stdout is the raw secret from libsecret; exit 2 missing, 3 locked, 4 read failed, 64 usage | `apps/desktop/src/preview/BrowserImport/ChromiumKeys.ts`, `LinuxBrowserSecret.ts` | Dropped: browser cookie import (21b-4 "Cases mapped in other files"). It reads a credential store, so D67 and D70 refuse it. |
| `native/kde-snap-shot` (`t3-kde-snap-shot`) | binary, stdio IPC | `apps/desktop/src/snapShot/KdeSnapShot.ts`, `DesktopSnapShot.ts` | `IPC-snap-shot-setup`, `IPC-snap-shot-queue` |
| `native/hyprland-snap-shot` (`t3-hyprland-snap-shot`) | binary; Wayland `hyprland_toplevel_export_v1`, `hyprland_toplevel_mapping_v1` | `apps/desktop/src/snapShot/HyprlandSnapShot.ts`, `DesktopSnapShot.ts` | `IPC-snap-shot-setup`, `IPC-snap-shot-queue` |

The two snap-shot binaries' IPC frames are not traced yet. Trace them before C2.
