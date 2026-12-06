# Future agent avatars

Provider avatar tiles are bundled locally for offline use in chat sessions.

- DeepSeek, Google Gemini, Mistral AI, Moonshot AI (Kimi), and OpenRouter marks are sourced from Simple Icons (CC0 artwork; trademark rights remain with their owners).
- OpenAI and Groq use neutral provider-initial tiles rather than approximated or unofficial marks.
- These identify the provider behind an agent; they are not portraits of individual models and do not imply endorsement.

The chat UI selects a tile by matching the provider identifier in the persisted agent display identity. Unknown providers retain the initials fallback.


## Individual agent identities

The shared `frontend/packages/agent-avatars` catalogue contains 40 original, offline-safe geometric avatar designs. Web and React Native render the same catalogue locally. Each real agent is assigned a design by hashing its immutable agent ID, so the visual identity remains stable across sessions and platforms. These designs are not agent records, provider identities, or mock execution agents.
