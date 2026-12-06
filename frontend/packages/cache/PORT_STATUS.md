# Funspot → Future cache parity matrix

Last audited against Funspot `master` and Future `master` on 2026-12-06.

This is a live implementation record. A foundation, type, key, or allowlist entry is not proof that a screen consumes the cache. “Not wired” means the corresponding Future UI/network path still needs migration and tests.

## Source-to-destination matrix

| Funspot source | Domain | Future destination | Screens / mutations | Status |
|---|---|---|---|---|
| `packages/core/src/queryClient.ts` | Shared query client, offline-first defaults, allowlist | `frontend/packages/cache/src/queryClient.ts` | Provider mounted at web/mobile roots; shared policy includes successful allowlisted queries, recursive credential rejection and mutation exclusion | Foundation wired |
| `packages/core/src/queries/queryKeys.ts` | Canonical keys and merge helpers | `frontend/packages/cache/src/queryKeys.ts` | Account/workspace-scoped keys, partial-row merge and bounded-list helpers; adopted by SessionsScreen on both clients | Partial |
| `packages/core/src/persistence/serialization.ts` | Date/undefined serialization, bounded snapshots | `frontend/packages/cache/src/serialization.ts` | Date/undefined roundtrip, query/byte/list bounds, media/binary omission and numeric-vector preservation covered by unit tests | Implemented; CI pending |
| `packages/storage/src/types.ts` | Platform-neutral persistence contract | TanStack `Persister` contract in `frontend/packages/cache/src/QueryProvider.tsx` | Shared provider consumes platform persister | Implemented |
| `apps/web/src/lib/query-persistence.ts` | AES-GCM IndexedDB persistence and key race protection | `frontend/packages/cache/src/persistence/webPersister.ts` | Web app root wired; desktop deliberately memory-only pending OS-keychain integration | Web wired; desktop partial |
| `packages/storage/src/mobile.ts` | SecureStore-protected AES-128 MMKV | `frontend/packages/cache/src/persistence/nativePersister.ts` | Android/iOS app root wired; physical-device verification pending | Wired; device verification pending |
| Flutter `AppCache` / `LocalDatabase` fixture fields | Fixtures, votes, voters, channels, counts, football chat, history, live events, aftermatch | No equivalent Future football domain/API currently identified | Not applicable unless a Future product surface/API is introduced | Not ported; domain applicability audit required |
| Funspot profile/account hooks | Profile and preferences | `queryKeys.profile`, `queryKeys.account`, `queryKeys.preferences` | Profile/avatar consumers still use existing Firebase/API state; auth boundary clearing is wired | Partial |
| Funspot channels/comrades | Channels and relationships | No direct Future equivalent; workspace membership/agent registry are related but not interchangeable | Workspace/agent screens need canonical hooks | Not wired |
| Funspot feed/posts/comments/likes/followers | Social feed | `queryKeys.exploreAgents`, `queryKeys.exploreComments` | Web/mobile SessionsScreen use shared listing/comment queries; reaction, publishing, moderation mutations still need canonical cache updates and pagination | Partial |
| Funspot messages/chat hooks | Chat messages and conversation history | `queryKeys.chats`, `queryKeys.chat`, `queryKeys.chatMessages` | Web/mobile SessionsScreen use shared conversation-list and chat-detail queries; message mutation paths, pagination, and child ChatsScreen consumers still need audit | Partial |
| Funspot notifications hooks | Notification pages and unread summaries | `queryKeys.notifications`, `queryKeys.notificationSummary` | Web/mobile SessionsScreen use the canonical notification page query; read/read-all mutations refresh it; separate unread summary and child modal consumers still need audit | Partial |
| Future-specific API contracts | Workspaces, agents, artifacts, tasks, task graphs | `queryKeys.workspaces/workspace/agents/artifacts/tasks/taskGraph` | Web/mobile SessionsScreen use shared queries for workspaces, agents, artifacts and tasks; task graph-specific data and all mutation invalidation still need wiring | Partial |
| Future-specific chat and Qoin APIs | Agent-attributed messages, session memory, retrieval traces/indexing status | `queryKeys.chatMessages/qoinMemory/qoinRetrievalTrace` | Chat detail cache includes existing agent-attributed messages and memory status; dedicated retrieval traces/indexing status and chat child consumers remain unwired | Partial |

## Platform status

| Platform | Shared query client | Durable cache | Connectivity / lifecycle | Account cleanup | Status |
|---|---|---|---|---|---|
| React web | Yes | AES-GCM encrypted IndexedDB with non-extractable CryptoKey and add()-based concurrent key creation | Browser focus/reconnect defaults | Firebase logout, expired session and account change clear memory + encrypted snapshot; BroadcastChannel notifies sibling tabs | Partial |
| Android | Yes | AES-128 encrypted MMKV; random key stored with Expo SecureStore | NetInfo and AppState wired | AuthGate clears memory + encrypted snapshot on logout/expired session/account change | Partial |
| iOS | Yes | AES-128 encrypted MMKV; SecureStore uses device-only Keychain accessibility | NetInfo and AppState wired | Shared React Native auth listener clears memory and encrypted snapshot on logout, expiry and account switch | Wired; physical-device verification pending |
| Tauri desktop | Yes, same React web entry and client | AES-GCM encrypted IndexedDB snapshot; 256-bit key stored in macOS Keychain, Windows Credential Manager or Linux Secret Service via Tauri command | Browser focus/reconnect defaults | Shared web AuthGate clears the encrypted snapshot on logout, expiry and account switch | Wired; OS-store availability and packaged-device verification pending |

## Current implementation commits

- `c88dc3dd5a34158aeae5863cfac720b6ccb0a357` — canonical Future query keys.
- `1d796b8d693a4b4870a0262b55a3f5263ff15334` — bounded serialization.
- `0be71d9b538cefbf8a5e7f5fdf789665e67ab0e2` — shared query client and persistence security filter.
- `f12f3ff09c3ca9c2d33e2850308d9e233f852bed` — encrypted IndexedDB persister.
- `9da152c5c301ed4340782f6bd1011266eac22d6b` — encrypted native MMKV persister.
- `bfd23ee2fcedd28f75abf70b94b2089bce9f9892` — shared persisted query provider.
- `7bdd72f3695c780278d207fd74be93e40e51cf02` — web startup integration.
- `9810675678e11fffae3720a22e1cceb66d7f5309` — mobile startup, NetInfo and AppState integration.
- `0f29c3c3da90dd98d39703d9ddfa60ae44a95b19` — first screen query wiring and parity status update.
- `341c68072cecab1e9d96297b483d52f06bf3c8d0` — workspace npm integration and CI workspace setup.
- `95cfd550264325c5f0a34b7b69d7f6fef63f67a9` — safe memory-only fallback on native persistence failures.
- `750edd5aa5aaf6ce80261e19ed026da5c38c2e67` — omit binary and oversized media content from snapshots.
- `af88e20cb0cab1745b5f4b3a3d9f98a6a334ccdb` — recursive credential filtering.
- `70c9949e6493cee1757acec70d9df85bef28963d` — fix mobile Qoin memory cache updater typing.
- `f5ae0acb9527c04505e5a3bf9188dd387fd9c0f4` — merge partial server rows without dropping existing fields.
- `d81868df13ed9529fcf37d04c3dcece5eae4172e` — preserve full numeric Qoin vectors while bounding record lists.
- `35fb3b0ce1fd692783ca5c1bff264c70cc73a501` — restore profile cache state in web and mobile.
- `135b8cda844571867cfadf693cc6d4ddea616bbd` — Tauri OS credential-store command for desktop cache encryption.
- `75dea8caba73c8c45a42f13c73727fdc2590e4c6` — AES-GCM desktop snapshot persistence backed by OS keyring.

## Known blockers / remaining work

1. Continue migrating real Future API reads from `frontend/apps/web/src/screens/SessionsScreen.tsx`, `frontend/apps/mobile/screens/SessionsScreen.tsx`, and child screens. Workspaces, agent registry, artifacts, tasks, conversation lists/details, notifications and Explore listings/comments now use canonical queries; other component-owned arrays and direct fetches remain.
2. Wire every mutation to canonical cache updates and optimistic rollback, including chats/messages, Explore reactions/comments, tasks, artifacts, notifications, and workspace changes.
3. Account/logout/expired-session clearing is wired in both AuthGate implementations and broadcasts to sibling web tabs. Continue auditing workspace transitions, delayed API responses and multi-tab persistence races.
4. Add domain-specific pagination, partial-response merge and stale-data UI; current shared list query wiring does not yet implement complete page merging.
5. Verify Tauri keyring behavior on packaged macOS, Windows and Linux builds. If the OS credential store or Web Crypto is unavailable, the desktop cache deliberately falls back to memory-only.
6. Add integration tests for cold/warm/offline startup, reconnect, account/workspace switches, logout during pending writes and agent identity preservation.
7. Run web build, mobile typecheck, desktop build and CI on the final commit. Latest observed mobile typecheck passed after its Qoin cache updater fix; the full run was cancelled by subsequent master pushes before the remaining platform jobs completed. Physical Android/iOS and multi-tab browser tests remain external verification gates.
8. The cache is not an authority for Qoin indexing, task execution, balances, transactions or provider credentials. Do not persist credentials or mutation queues.
