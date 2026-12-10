# Future conversation-first interface

This document records the user-facing rules for the Future app so platform ports do not reintroduce workspace-dashboard UI.

## Home

- The home screen is the conversation list only.
- List real conversations across the user's workspaces, sorted by most recently updated.
- A row contains only the conversation title and its real last-message preview when one exists.
- Provide a compact new-chat action. Creating a chat sends the entered text as its first prompt.
- Do not create fake/example chat records or starter cards.
- Do not show workspace pickers, workspace dashboards, "Start here", "Your workspace", "Create workspace", agent circles, agent counts, collaboration statistics, timestamps, progress bars, or status metadata on chat rows.
- Workspace records remain backend context; an initial personal workspace may be provisioned silently when required.

## Conversation

- Opening a row opens that conversation directly.
- Use the conversation's actual title in its header. Keep the back action visible while details load.
- Keep the transcript scrollable and the composer docked at the bottom.
- Input and send action stay on one horizontal row. Use an icon-only paper-plane send action; sending progress belongs inside that action, not in a separate transcript status row.
- Keep archive as a conversation overflow action, not a top-level navigation destination.
- Do not expose workspace analytics or agent-orchestration dashboards in the conversation. Agent context and coordination are internal; user-facing agent outputs may appear in the conversation.

## Agents and context

- Agents receive the relevant workspace, source conversation/session history, task objective, shared task contract, and retrieved memory/context through the execution pipeline.
- Do not display decorative agent circles or expose manual agent assignment on home.
- Keep "Add agent" visible but disabled for ordinary users.

## Platforms and styling

- Apply the same behavior to native Android/iOS, mobile web, desktop web, and Tauri. Tauri consumes the shared web frontend.
- Chat rows and conversation surfaces use the app canvas token, not a contrasting card surface or border.
- Future's brand palette is cyan `#22D3EE`, sky `#38A8F8`, blue `#2F6BFF`, indigo `#4338CA`, violet `#8B5CF6`, and purple `#A855F7`. Dark mode uses a midnight-blue canvas; semantic success/warning/error colors remain separate.
