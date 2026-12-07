import { useEffect, useRef, useState } from "react";
import { useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import { queryKeys, mergeById } from "../../../../packages/cache/src/queryKeys";
import { futureQueryClient, invalidateCachesForMutation } from "../../../../packages/cache/src/queryClient";
import { clearPrivateCache } from "../../../../packages/cache/src/queryClient";
import { webQueryPersister } from "../../../../packages/cache/src/persistence/webPersister";
import type { FormEvent } from "react";
import WorkspaceView from "../views/WorkspaceView";
import HomeScreen from "./HomeScreen";
import SessionPanel from "./ChatsScreen";
import ExploreScreen from "./ExploreScreen";
import ProfileModal from "../modals/ProfileModal";
import SessionCard from "../views/SessionCard";
import AgentAvatar from "../views/AgentAvatar";
import ChatMessageBubble from "../views/ChatMessageBubble";
type GoogleUser = { uid: string; displayName: string | null; email: string | null; photoURL: string | null };
type LiveAgentDelta = { id: string; chat_id: string; run_id: string; agent_id: string; model_id: string; stage: string; node_id?: string | null; content: string; updated_at: string };
import { auth } from "../firebase";
import { getRegisteredBrowserPushToken, registerForBrowserPush } from "../firebase-messaging";
import { uploadProfilePhoto } from "../firebase-storage";
import { GoogleAuthProvider, onAuthStateChanged, signInWithPopup, signOut as firebaseSignOut, updateProfile } from "firebase/auth";
declare global { interface Window { google?: any } }


import { apiErrorFromResponse, normalizeClientError, reportClientError } from "../../../../packages/contracts/src/errors";
import type {
  Agent, Artifact, Health, Task, Workspace, Chat, ChatDetail, ChatMessage,
  ProjectMemoryEntry, QoinVectorSnapshot, HandoverContext, ProgressiveMemoryContext, AgentSessionMemoryContext,
  QoinMemoryIndexReceipt, ExploreAgent, ExploreComment, ModerationReport, Notification, NotificationPage
} from "../../../../packages/contracts/src";


const API_BASE_URL = (import.meta.env.VITE_FUTURE_API_URL ?? "").replace(/\/$/, "");


const api = async <T,>(path: string, init?: RequestInit): Promise<T> => {
  // Firebase restores persisted browser sessions asynchronously. Never issue a
  // protected API request while that restoration is still in progress, or with
  // an absent token (which the backend correctly rejects as AUTHENTICATION_REQUIRED).
  const firebaseAuth = auth;
  if (!firebaseAuth) throw new Error("Google authentication is not configured.");
  let currentUser: NonNullable<typeof firebaseAuth.currentUser>;
  let token: string;
  try {
    await firebaseAuth.authStateReady();
    const restoredUser = firebaseAuth.currentUser;
    if (!restoredUser) throw new Error("Sign in to Future before loading workspace data.");
    currentUser = restoredUser;
    token = await currentUser.getIdToken();
    if (firebaseAuth.currentUser !== currentUser) {
      throw new Error("Your Google sign-in changed while preparing the request. Please retry.");
    }
  } catch (cause) {
    const error = normalizeClientError(cause, "Could not restore your Google sign-in session.");
    reportClientError("Prepare Google authentication", error);
    throw error;
  }

  const send = async (bearerToken: string): Promise<Response> => fetch(`${API_BASE_URL}${path}`, {
    ...init,
    headers: { "Content-Type": "application/json", ...init?.headers, Authorization: `Bearer ${bearerToken}` }
  });

  let response: Response;
  try {
    response = await send(token);
    if (response.status === 401 && firebaseAuth.currentUser === currentUser) {
      // Firebase ID tokens are short-lived. Refresh once before ending a valid session.
      token = await currentUser.getIdToken(true);
      response = await send(token);
    }
  } catch (cause) {
    const error = normalizeClientError(cause, `Unable to reach the Future API for ${path}.`);
    reportClientError(`API request ${path}`, error);
    throw error;
  }

  if (!response.ok) {
    const error = await apiErrorFromResponse(response, `Future API request failed for ${path}.`);
    if (
      response.status === 401
      && firebaseAuth.currentUser === currentUser
      && (error.code === "AUTHENTICATION_REQUIRED" || error.code === "GOOGLE_TOKEN_INVALID")
    ) {
      window.dispatchEvent(new Event("future:auth-expired"));
    }
    reportClientError(`API request ${path}`, error);
    throw error;
  }
  if (init?.method) invalidateCachesForMutation(futureQueryClient, path, init.method);
  if (response.status === 204) return undefined as T;
  return response.json() as Promise<T>;
};

function supervisorStatusLabel(status: string): string {
  const labels: Record<string, string> = {
    collecting_checklists: "Planning",
    discussing: "Discussing",
    ready_for_workers: "Working",
    workers_running: "Working",
    awaiting_checks: "Checking",
    awaiting_reviews: "Reviewing",
    repair_required: "Repairing",
    accepted: "Complete",
    needs_human: "NeedsHuman",
    failed: "Failed",
  };
  return labels[status] ?? status.replaceAll("_", " ");
}

function taskProgress(status: string): number {
  switch (status) {
    case "completed": return 100;
    case "accepted": return 90;
    case "review_required":
    case "submitted": return 80;
    case "in_progress": return 60;
    case "acknowledged": return 30;
    case "offered": return 10;
    case "changes_requested": return 55;
    default: return 0;
  }
}

function WorkspaceApp({ user, onSignOut, onProfileUpdated }: { user: GoogleUser; onSignOut: () => void; onProfileUpdated: (updates: Partial<GoogleUser>) => void }) {
  const queryClient = useQueryClient();
  const profileQuery = useQuery<GoogleUser>({
    queryKey: queryKeys.profile(user.uid),
    queryFn: async () => user,
    enabled: false,
    initialData: user,
  });
  const profile = profileQuery.data ?? user;
  useEffect(() => {
    queryClient.setQueryData(queryKeys.profile(user.uid), user);
  }, [queryClient, user.uid, profile.displayName, profile.email, profile.photoURL]);
  const workspacesQuery = useQuery({ queryKey: queryKeys.workspaces(user.uid), queryFn: () => api<Workspace[]>("/api/v1/workspaces") });
  const workspaces = workspacesQuery.data ?? [];
  const [selected, setSelected] = useState<Workspace | null>(null);

  // Workspace event stream: one-use tickets keep Firebase tokens out of WebSocket URLs.
  useEffect(() => {
    const workspaceId = selected?.id;
    if (!workspaceId) return;
    let stopped = false;
    let socket: WebSocket | null = null;
    let reconnectTimer: number | undefined;
    let attempt = 0;
    let lastSequence = 0;
    let invalidateTimer: number | undefined;
    const invalidateWorkspace = () => {
      if (invalidateTimer !== undefined) window.clearTimeout(invalidateTimer);
      invalidateTimer = window.setTimeout(() => {
        invalidateTimer = undefined;
        void queryClient.invalidateQueries({ predicate: query => query.queryKey.includes(workspaceId) });
      }, 180);
    };
    const replayHistory = async () => {
      let replayCursor = lastSequence;
      try {
        // The durable cursor is workspace-global, so a reconnect can recover
        // execution events from every Session without skipping another chat's sequence.
        for (let page = 0; page < 10; page += 1) {
          const result = await api<{
            events: Array<{ sequence?: number }>;
          }>(`/api/v1/workspaces/${workspaceId}/realtime/events?after=${replayCursor}&limit=500`);
          if (result.events.length === 0) break;
          const nextSequence = result.events.reduce(
            (maximum, item) => Math.max(maximum, item.sequence ?? 0),
            replayCursor,
          );
          if (nextSequence <= replayCursor) break;
          replayCursor = nextSequence;
          if (result.events.length < 500) break;
        }
      } catch {
        // Persisted chat/run endpoints remain the source of truth if replay
        // temporarily fails; the next reconnect retries from the last cursor.
      }
      lastSequence = Math.max(lastSequence, replayCursor);
      invalidateWorkspace();
    };
    const connect = async () => {
      if (stopped || document.visibilityState === "hidden") return;
      try {
        const ticket = await api<{ ticket: string }>(`/api/v1/workspaces/${workspaceId}/realtime/ticket`, { method: "POST" });
        if (stopped) return;
        const base = API_BASE_URL || window.location.origin;
        const wsBase = base.replace(/^http:/, "ws:").replace(/^https:/, "wss:");
        socket = new WebSocket(`${wsBase}/api/v1/workspaces/${workspaceId}/realtime?ticket=${encodeURIComponent(ticket.ticket)}`);
        socket.onopen = () => { attempt = 0; queryClient.removeQueries({ queryKey: ["chat-live-deltas", user.uid] }); void replayHistory(); };
        socket.onmessage = event => {
          try {
            const message = JSON.parse(String(event.data)) as {
              kind?: string;
              workspace_id?: string;
              chat_id?: string | null;
              sequence?: number;
              payload?: Record<string, unknown>;
            };
            if (message.kind === "chat.agent.delta" && message.workspace_id === workspaceId && message.chat_id && typeof message.payload?.delta === "string") {
              const payload = message.payload ?? {};
              const id = [payload.run_id, payload.agent_id, payload.stage, payload.node_id ?? "none"].join(":");
              const key = ["chat-live-deltas", user.uid, message.chat_id];
              queryClient.setQueryData<LiveAgentDelta[]>(key, current => {
                const items = current ?? [];
                const previous = items.find(item => item.id === id);
                const next: LiveAgentDelta = {
                  id, chat_id: message.chat_id!, run_id: String(payload.run_id ?? ""),
                  agent_id: String(payload.agent_id ?? ""), model_id: String(payload.model_id ?? ""),
                  stage: String(payload.stage ?? "worker"), node_id: typeof payload.node_id === "string" ? payload.node_id : null,
                  content: (previous?.content ?? "") + String(payload.delta),
                  updated_at: new Date().toISOString(),
                };
                return previous ? items.map(item => item.id === id ? next : item) : [...items, next];
              });
              return;
            }
            if (message.kind === "chat.agent.delta.clear" && message.workspace_id === workspaceId && message.chat_id) {
              const payload = message.payload ?? {};
              const key = ["chat-live-deltas", user.uid, message.chat_id];
              queryClient.setQueryData<LiveAgentDelta[]>(key, current => (current ?? []).filter(item =>
                !(item.run_id === String(payload.run_id ?? "") && item.model_id === String(payload.model_id ?? "") && (payload.node_id == null || item.node_id === String(payload.node_id)))
              ));
              return;
            }
            if (message.kind === "chat.agent.message" && message.workspace_id === workspaceId && message.chat_id) {
              const payload = message.payload ?? {};
              const key = ["chat-live-deltas", user.uid, message.chat_id];
              queryClient.setQueryData<LiveAgentDelta[]>(key, current => (current ?? []).filter(item =>
                !(item.run_id === String(payload.run_id ?? "") && item.model_id === String(payload.model_id ?? "") && (payload.node_id == null || item.node_id === String(payload.node_id)))
              ));
            }
            if (typeof message.sequence === "number") {
              lastSequence = Math.max(lastSequence, message.sequence);
            }
            if (message.kind === "stream.gap") void replayHistory();
            else if (message.workspace_id === workspaceId) invalidateWorkspace();
          } catch { void replayHistory(); }
        };
        socket.onclose = () => {
          if (stopped || document.visibilityState === "hidden") return;
          const delay = Math.min(15000, 500 * (2 ** Math.min(attempt++, 5))) + Math.floor(Math.random() * 300);
          reconnectTimer = window.setTimeout(() => { void connect(); }, delay);
        };
        socket.onerror = () => socket?.close();
      } catch {
        if (!stopped) {
          const delay = Math.min(15000, 700 * (2 ** Math.min(attempt++, 5)));
          reconnectTimer = window.setTimeout(() => { void connect(); }, delay);
        }
      }
    };
    const onVisibility = () => {
      if (document.visibilityState === "hidden") {
        if (reconnectTimer) window.clearTimeout(reconnectTimer);
        socket?.close();
      } else if (!socket || socket.readyState === WebSocket.CLOSED) {
        void connect();
      }
    };
    document.addEventListener("visibilitychange", onVisibility);
    void connect();
    return () => {
      stopped = true;
      document.removeEventListener("visibilitychange", onVisibility);
      if (reconnectTimer) window.clearTimeout(reconnectTimer);
      if (invalidateTimer !== undefined) window.clearTimeout(invalidateTimer);
      socket?.close();
    };
  }, [selected?.id, user.uid, queryClient]);
  const agentsQuery = useQuery({ queryKey: queryKeys.agents(user.uid, selected?.id ?? "none"), queryFn: () => api<Agent[]>(`/api/v1/workspaces/${selected!.id}/agents`), enabled: Boolean(selected?.id) });
  const artifactsQuery = useQuery({ queryKey: queryKeys.artifacts(user.uid, selected?.id ?? "none"), queryFn: () => api<Artifact[]>(`/api/v1/workspaces/${selected!.id}/artifacts`), enabled: Boolean(selected?.id) });
  const tasksQuery = useQuery({ queryKey: queryKeys.tasks(user.uid, selected?.id ?? "none"), queryFn: () => api<Task[]>(`/api/v1/workspaces/${selected!.id}/tasks`), enabled: Boolean(selected?.id) });
  const agents = agentsQuery.data ?? [];
  const artifacts = artifactsQuery.data ?? [];
  const tasks = tasksQuery.data ?? [];
  const chatsQuery = useQuery({ queryKey: queryKeys.chats(user.uid, selected?.id ?? "none"), queryFn: () => api<Chat[]>(`/api/v1/workspaces/${selected!.id}/chats`), enabled: Boolean(selected?.id) });
  const chats = chatsQuery.data ?? [];
  const setChats = (updater: Chat[] | ((current: Chat[]) => Chat[])) => {
    queryClient.setQueryData<Chat[]>(queryKeys.chats(user.uid, selected?.id ?? "none"), (current: Chat[] | undefined) =>
      typeof updater === "function" ? updater(current ?? []) : updater
    );
  };
  const [activeView, setActiveView] = useState<"chats" | "explore">("chats");
  const [profileOpen, setProfileOpen] = useState(false);
  const [availableAgentsOpen, setAvailableAgentsOpen] = useState(false);
  const [menuOpen, setMenuOpen] = useState(false);
  const [mobileConversationOpen, setMobileConversationOpen] = useState(false);
  const [exploreSort, setExploreSort] = useState<"recent" | "popular" | "discussed">("recent");
  const exploreAgentsQuery = useQuery({
    queryKey: queryKeys.exploreAgents(user.uid, exploreSort),
    queryFn: () => api<ExploreAgent[]>(`/api/v1/explore/agents?sort=${exploreSort}&limit=30&offset=0`),
    enabled: activeView === "explore",
  });
  const exploreAgents = exploreAgentsQuery.data ?? [];
  const [selectedExploreAgent, setSelectedExploreAgent] = useState<ExploreAgent | null>(null);
  const exploreCommentQueries = useQueries({
    queries: exploreAgents.map(listing => ({
      queryKey: queryKeys.exploreComments(user.uid, listing.id),
      queryFn: () => api<ExploreComment[]>(`/api/v1/explore/agents/${listing.id}/comments?limit=50&offset=0`),
    })),
  });
  const exploreComments = Object.fromEntries(exploreAgents.map((listing, index) => [listing.id, exploreCommentQueries[index]?.data ?? []]));
  const [exploreDrafts, setExploreDrafts] = useState<Record<string, string>>({});
  const [editingCommentId, setEditingCommentId] = useState<string | null>(null);
  const [editingCommentDraft, setEditingCommentDraft] = useState("");
  const [reportTarget, setReportTarget] = useState<{ listingId: string; commentId?: string } | null>(null);
  const [reportReason, setReportReason] = useState("");
  const [moderationReports, setModerationReports] = useState<Record<string, ModerationReport[]>>({});
  const [moderationOpenListing, setModerationOpenListing] = useState<string | null>(null);
  const [replyTarget, setReplyTarget] = useState<{ listingId: string; parentId: string } | null>(null);
  const [publishAgentId, setPublishAgentId] = useState("");
  const [publishDescription, setPublishDescription] = useState("");
  const [publishCategory, setPublishCategory] = useState("Productivity");
  const notificationsQuery = useQuery({ queryKey: queryKeys.notifications(user.uid), queryFn: () => api<NotificationPage>("/api/v1/notifications?limit=30&offset=0") });
  const notifications = notificationsQuery.data?.items ?? [];
  const notificationUnread = notificationsQuery.data?.unread_count ?? 0;
  const [notificationOpen, setNotificationOpen] = useState(false);
  const [activeChat, setActiveChat] = useState<string>("");
  const chatDetailQuery = useQuery({
    queryKey: queryKeys.chat(user.uid, selected?.id ?? "none", activeChat || "none"),
    queryFn: async () => {
      const detail = await api<ChatDetail>(`/api/v1/workspaces/${selected!.id}/chats/${activeChat}`);
      queryClient.setQueryData(queryKeys.chatMessages(user.uid, selected!.id, activeChat), detail.messages);
      return detail;
    },
    enabled: Boolean(selected?.id && activeChat),
  });
  const chatDetail = chatDetailQuery.data ?? null;
  const chatMessagesQuery = useQuery<ChatMessage[]>({
    queryKey: queryKeys.chatMessages(user.uid, selected?.id ?? "none", activeChat || "none"),
    queryFn: async () => chatDetail?.messages ?? [],
    enabled: false,
    initialData: () => chatDetail?.messages,
  });
  const chatMessages = chatMessagesQuery.data ?? chatDetail?.messages ?? [];
  const liveDeltasQuery = useQuery<LiveAgentDelta[]>({
    queryKey: ["chat-live-deltas", user.uid, activeChat || "none"],
    queryFn: async () => [],
    initialData: [],
    enabled: Boolean(selected?.id && activeChat),
    staleTime: Infinity,
  });
  const liveDeltas = liveDeltasQuery.data ?? [];
  const [sendingChats, setSendingChats] = useState<Record<string, boolean>>({});
  const chatSending = Boolean(sendingChats[activeChat]);
  const activeSupervisorRun = [...(chatDetail?.supervisor_runs ?? [])].reverse().find(run =>
    ["collecting_checklists", "discussing", "ready_for_workers", "workers_running", "awaiting_checks", "awaiting_reviews", "repair_required"].includes(run.status)
  );
  const progressLabel = chatSending ? "Sending your message" : activeSupervisorRun ? supervisorStatusLabel(activeSupervisorRun.status) : "";
  const setChatDetail = (value: ChatDetail | null) => {
    const key = queryKeys.chat(user.uid, selected?.id ?? "none", activeChat || "none");
    if (value) {
      queryClient.setQueryData(key, value);
      queryClient.setQueryData(queryKeys.chatMessages(user.uid, selected?.id ?? "none", activeChat || "none"), value.messages);
    } else {
      queryClient.removeQueries({ queryKey: key, exact: true });
      queryClient.removeQueries({ queryKey: queryKeys.chatMessages(user.uid, selected?.id ?? "none", activeChat || "none"), exact: true });
    }
  };
  const [chatTitle, setChatTitle] = useState("");
  const [messageDraft, setMessageDraft] = useState("");
  const [memoryDraft, setMemoryDraft] = useState("");
  const [memoryType, setMemoryType] = useState<ProjectMemoryEntry["type"]>("note");
  const [editingMemoryId, setEditingMemoryId] = useState("");
  const [editMemoryDraft, setEditMemoryDraft] = useState("");
  const [name, setName] = useState("");
  const [artifactTitle, setArtifactTitle] = useState("");
  const [artifactContent, setArtifactContent] = useState("");
  const [health, setHealth] = useState<Health | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [avatarBusy, setAvatarBusy] = useState(false);
  const [qoinSymbol, setQoinSymbol] = useState("BTCUSDT");
  const qoinVectorQuery = useQuery({
    queryKey: queryKeys.qoinVector(user.uid, selected?.id ?? "none", qoinSymbol.trim()),
    queryFn: () => api<QoinVectorSnapshot>(`/api/v1/workspaces/${selected!.id}/memory/qoin-vector?symbol=${encodeURIComponent(qoinSymbol.trim())}`),
    enabled: false,
  });
  const qoinVector = qoinVectorQuery.data ?? null;
  const setQoinVector = (value: QoinVectorSnapshot | null) => {
    const key = queryKeys.qoinVector(user.uid, selected?.id ?? "none", qoinSymbol.trim());
    if (value) queryClient.setQueryData(key, value);
    else queryClient.removeQueries({ queryKey: key, exact: true });
  };
  const [handoverAgentId, setHandoverAgentId] = useState("");
  const [handoverTaskId, setHandoverTaskId] = useState("");
  type CachedQoinMemory = { handover: HandoverContext | null; progressive: ProgressiveMemoryContext | null; sessionContext: AgentSessionMemoryContext | null; updatedAt: number };
  const qoinMemoryKey = queryKeys.qoinMemory(user.uid, selected?.id ?? "none", activeChat || "workspace");
  const qoinMemoryQuery = useQuery<CachedQoinMemory>({ queryKey: qoinMemoryKey, queryFn: async () => ({ handover: null, progressive: null, sessionContext: null, updatedAt: Date.now() }), enabled: false });
  const updateQoinMemory = (patch: Partial<CachedQoinMemory>) => queryClient.setQueryData<CachedQoinMemory>(qoinMemoryKey, (current: CachedQoinMemory | undefined) => ({ handover: null, progressive: null, sessionContext: null, ...(current ?? {}), ...patch, updatedAt: Date.now() }));
  const handover = qoinMemoryQuery.data?.handover ?? null;
  const progressiveContext = qoinMemoryQuery.data?.progressive ?? null;
  const sessionContext = qoinMemoryQuery.data?.sessionContext ?? null;
  const setHandover = (value: HandoverContext | null) => updateQoinMemory({ handover: value });
  const setProgressiveContext = (value: ProgressiveMemoryContext | null) => updateQoinMemory({ progressive: value });
  const setSessionContext = (value: AgentSessionMemoryContext | null) => updateQoinMemory({ sessionContext: value });
  const [qoinNotice, setQoinNotice] = useState("");

  async function refreshWorkspaces() {
    const [items, status] = await Promise.all([
      queryClient.fetchQuery({ queryKey: queryKeys.workspaces(user.uid), queryFn: () => api<Workspace[]>("/api/v1/workspaces") }),
      api<Health>("/health")
    ]);
    setHealth(status);
    setSelected(current => current ?? items[0] ?? null);
    setError("");
  }

  async function changeProfilePhoto(file: File) {
    const currentUser = auth?.currentUser;
    if (!currentUser) return;
    setAvatarBusy(true);
    setError("");
    try {
      if (!/^image\/(jpeg|png|webp|gif)$/.test(file.type)) throw new Error("Choose a JPEG, PNG, WebP, or GIF image.");
      if (file.size > 5 * 1024 * 1024) throw new Error("Profile images must be 5 MB or smaller.");
      const uploaded = await uploadProfilePhoto(user.uid, file);
      await updateProfile(currentUser, { photoURL: uploaded.downloadUrl });
      await currentUser.getIdToken(true);
      onProfileUpdated({ photoURL: uploaded.downloadUrl });
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "Could not update the profile photo.");
    } finally {
      setAvatarBusy(false);
    }
  }

  async function refreshWorkspace(workspace: Workspace) {
    const [agentItems] = await Promise.all([
      queryClient.fetchQuery({ queryKey: queryKeys.agents(user.uid, workspace.id), queryFn: () => api<Agent[]>(`/api/v1/workspaces/${workspace.id}/agents`) }),
      queryClient.fetchQuery({ queryKey: queryKeys.artifacts(user.uid, workspace.id), queryFn: () => api<Artifact[]>(`/api/v1/workspaces/${workspace.id}/artifacts`) }),
      queryClient.fetchQuery({ queryKey: queryKeys.tasks(user.uid, workspace.id), queryFn: () => api<Task[]>(`/api/v1/workspaces/${workspace.id}/tasks`) })
    ]);
    const chatItems = await queryClient.fetchQuery({ queryKey: queryKeys.chats(user.uid, workspace.id), queryFn: () => api<Chat[]>(`/api/v1/workspaces/${workspace.id}/chats`) });
    setChats(chatItems);
    setActiveChat(current => current && chatItems.some(chat => chat.id === current) ? current : chatItems[0]?.id ?? "");
    if (activeChat && !chatItems.some(chat => chat.id === activeChat)) setChatDetail(null);
    setHandoverAgentId(current => agentItems.some(agent => agent.id === current) ? current : agentItems[0]?.id ?? "");
  }


  async function refreshNotifications() {
    await queryClient.fetchQuery({
      queryKey: queryKeys.notifications(user.uid),
      queryFn: () => api<NotificationPage>("/api/v1/notifications?limit=30&offset=0"),
    });
  }

  async function openNotification(item: Notification) {
    await api(`/api/v1/notifications/${item.id}/read`, { method: "POST" });
    setNotificationOpen(false);
    if (item.entity_type === "chat" && item.workspace_id) {
      const workspace = workspaces.find(candidate => candidate.id === item.workspace_id);
      if (workspace) {
        setSelected(workspace);
        setActiveChat(item.entity_id);
        setActiveView("chats");
        setMobileConversationOpen(true);
      }
    } else if (item.entity_type === "task" && item.workspace_id) {
      const workspace = workspaces.find(candidate => candidate.id === item.workspace_id);
      if (workspace) setSelected(workspace);
      setActiveView("chats");
    } else {
      setActiveView("explore");
    }
    await refreshNotifications();
  }

  async function markAllNotificationsRead() {
    await api("/api/v1/notifications/read-all", { method: "POST" });
    await refreshNotifications();
  }

  async function openExploreAgent(listing: ExploreAgent) {
    setBusy(true); setError(""); try {
      const detail = await queryClient.fetchQuery({
        queryKey: queryKeys.exploreAgent(user.uid, listing.id),
        queryFn: () => api<ExploreAgent>(`/api/v1/explore/agents/${listing.id}`),
      });
      setSelectedExploreAgent(detail);
    } catch (cause) { setError(cause instanceof Error ? cause.message : "Could not load agent details."); } finally { setBusy(false); }
  }

  async function refreshExplore() {
    const listings = await queryClient.fetchQuery({
      queryKey: queryKeys.exploreAgents(user.uid, exploreSort),
      queryFn: () => api<ExploreAgent[]>(`/api/v1/explore/agents?sort=${exploreSort}&limit=30&offset=0`),
    });
    await Promise.all(listings.map(listing => queryClient.fetchQuery({
      queryKey: queryKeys.exploreComments(user.uid, listing.id),
      queryFn: () => api<ExploreComment[]>(`/api/v1/explore/agents/${listing.id}/comments?limit=50&offset=0`),
    })));
  }

  async function loadMoreExploreComments(listingId: string) {
    const key = queryKeys.exploreComments(user.uid, listingId);
    const current = queryClient.getQueryData<ExploreComment[]>(key) ?? [];
    const next = await api<ExploreComment[]>(`/api/v1/explore/agents/${listingId}/comments?limit=50&offset=${current.length}`);
    queryClient.setQueryData<ExploreComment[]>(key, (cached: ExploreComment[] | undefined) => mergeById(cached, next, comment => comment.id));
  }

  async function publishExploreAgent(event: FormEvent<HTMLFormElement>) {
    if (!selected || !publishAgentId || !publishDescription.trim() || !publishCategory.trim()) return;
    await runForm(event, async () => {
      await api(`/api/v1/workspaces/${selected.id}/agents/${publishAgentId}/publish`, {
        method: "POST",
        body: JSON.stringify({ description: publishDescription.trim(), category: publishCategory.trim() })
      });
      setPublishDescription("");
      await refreshExplore();
    });
  }

  async function toggleExploreAction(path: string) {
    setBusy(true);
    setError("");
    try {
      await api(path, { method: "POST" });
      await refreshExplore();
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "Explore action failed.");
    } finally { setBusy(false); }
  }

  async function submitExploreComment(listingId: string, parentId: string | null = null) {
    const body = exploreDrafts[listingId]?.trim() ?? "";
    if (!body) return;
    setBusy(true);
    setError("");
    try {
      await api(`/api/v1/explore/agents/${listingId}/comments`, {
        method: "POST",
        body: JSON.stringify({ body, parent_comment_id: parentId })
      });
      setExploreDrafts(current => ({ ...current, [listingId]: "" }));
      setReplyTarget(null);
      await refreshExplore();
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "Could not post comment.");
    } finally { setBusy(false); }
  }

  async function toggleCommentLike(commentId: string) {
    await toggleExploreAction(`/api/v1/explore/comments/${commentId}/like`);
  }

  async function loadModerationReports(listingId: string) {
    const reports = await queryClient.fetchQuery({
      queryKey: queryKeys.moderationReports(user.uid, listingId),
      queryFn: () => api<ModerationReport[]>(`/api/v1/explore/agents/${listingId}/reports?limit=50&offset=0`),
    });
    setModerationReports(current => ({ ...current, [listingId]: reports }));
    setModerationOpenListing(listingId);
  }

  async function resolveModerationReport(listingId: string, reportId: string, action: "dismiss" | "hide_comment") {
    setBusy(true);
    try {
      await api(`/api/v1/explore/reports/${reportId}/resolve`, { method: "POST", body: JSON.stringify({ action }) });
      await loadModerationReports(listingId);
      await refreshExplore();
    } catch (cause) { setError(cause instanceof Error ? cause.message : "Could not resolve report."); }
    finally { setBusy(false); }
  }

  async function submitExploreReport() {
    if (!reportTarget || !reportReason.trim()) return;
    setBusy(true);
    try {
      await api("/api/v1/explore/reports", { method: "POST", body: JSON.stringify({ listing_id: reportTarget.listingId, comment_id: reportTarget.commentId ?? null, reason: reportReason.trim() }) });
      setReportTarget(null);
      setReportReason("");
    } catch (cause) { setError(cause instanceof Error ? cause.message : "Could not submit report."); }
    finally { setBusy(false); }
  }

  async function saveExploreComment(commentId: string) {
    if (!editingCommentDraft.trim()) return;
    setBusy(true);
    try {
      await api(`/api/v1/explore/comments/${commentId}`, { method: "PATCH", body: JSON.stringify({ body: editingCommentDraft.trim() }) });
      setEditingCommentId(null);
      setEditingCommentDraft("");
      await refreshExplore();
    } catch (cause) { setError(cause instanceof Error ? cause.message : "Could not edit comment."); }
    finally { setBusy(false); }
  }

  async function deleteExploreComment(commentId: string) {
    setBusy(true);
    try {
      await api(`/api/v1/explore/comments/${commentId}`, { method: "DELETE" });
      await refreshExplore();
    } catch (cause) { setError(cause instanceof Error ? cause.message : "Could not delete comment."); }
    finally { setBusy(false); }
  }

  async function unpublishExploreAgent(listing: ExploreAgent) {
    setBusy(true);
    try {
      await api(`/api/v1/workspaces/${listing.workspace_id}/agents/${listing.agent_id}/publish`, { method: "DELETE" });
      await refreshExplore();
    } catch (cause) { setError(cause instanceof Error ? cause.message : "Could not unpublish agent."); }
    finally { setBusy(false); }
  }

  async function startExploreConversation(listing: ExploreAgent) {
    if (!selected) return;
    setBusy(true);
    setError("");
    try {
      const chat = await api<Chat>(`/api/v1/workspaces/${selected.id}/chats`, {
        method: "POST",
        body: JSON.stringify({ title: listing.title })
      });
      setChats(current => [chat, ...current]);
      setActiveChat(chat.id);
      setActiveView("chats");
      setMobileConversationOpen(true);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "Could not start a session.");
    } finally { setBusy(false); }
  }

  useEffect(() => {
    void refreshNotifications().catch(cause => reportClientError("Background notification or chat refresh", cause));
  }, []);

  useEffect(() => {
    const handlePush = () => {
      void refreshNotifications().catch(() => undefined);
    };
    window.addEventListener("future:push-message", handlePush);
    return () => window.removeEventListener("future:push-message", handlePush);
  }, [user.uid]);

  useEffect(() => {
    let active = true;
    void registerForBrowserPush(payload => {
      window.dispatchEvent(new CustomEvent("future:push-message", { detail: payload }));
    })
      .then(token => {
        if (!active || !token) return;
        return api("/api/v1/notifications/devices", {
          method: "POST",
          body: JSON.stringify({ token, platform: "web" })
        });
      })
      .catch(() => undefined);
    return () => { active = false; };
  }, [user.uid]);

  useEffect(() => {
    void refreshWorkspaces().catch(cause => setError(cause instanceof Error ? cause.message : "Could not reach the Future API."));
  }, []);

  useEffect(() => {
    if (activeView === "explore") {
      void refreshExplore().catch(cause => setError(cause instanceof Error ? cause.message : "Could not load Explore."));
    }
  }, [activeView, exploreSort, selected?.id]);

  useEffect(() => {
    if (selected) {
      setHandover(null);
      setProgressiveContext(null);
      setSessionContext(null);
      setQoinNotice("");
      void refreshWorkspace(selected).catch(cause => setError(cause instanceof Error ? cause.message : "Could not load workspace."));
    }
  }, [selected?.id]);

  useEffect(() => {
    if (!selected || !activeChat) { setChatDetail(null); return; }
    const workspaceId = selected.id;
    const chatId = activeChat;
    const refreshSession = async () => {
      await api(`/api/v1/workspaces/${workspaceId}/chats/${chatId}/read`, { method: "POST" });
      const [detail, items] = await Promise.all([
        queryClient.fetchQuery({ queryKey: queryKeys.chat(user.uid, workspaceId, chatId), queryFn: () => api<ChatDetail>(`/api/v1/workspaces/${workspaceId}/chats/${chatId}`) }),
        queryClient.fetchQuery({ queryKey: queryKeys.chats(user.uid, workspaceId), queryFn: () => api<Chat[]>(`/api/v1/workspaces/${workspaceId}/chats`) })
      ]);
      setChatDetail(detail);
      setChats(items);
    };
    void refreshSession()
      .catch(cause => setError(cause instanceof Error ? cause.message : "Could not load session."));
    // A Session is a live view of its persisted run. Refresh only while it is open
    // so asynchronously completed supervisor work appears without reopening it.
    const poll = window.setInterval(() => {
      void refreshSession().catch(cause => setError(cause instanceof Error ? cause.message : "Could not refresh session."));
    }, 5_000);
    return () => { window.clearInterval(poll); };
  }, [selected?.id, activeChat]);

  async function createChat(event: FormEvent<HTMLFormElement>) {
    if (!selected) return;
    await runForm(event, async () => {
      const chat = await api<Chat>(`/api/v1/workspaces/${selected.id}/chats`, {
        method: "POST", body: JSON.stringify({ title: chatTitle.trim() })
      });
      const initialPrompt = chatTitle.trim();
      setChatTitle("");
      setChats(current => [chat, ...current]);
      setActiveChat(chat.id);
      setMobileConversationOpen(true);

      // The text used to start a Chat is also its first prompt. Creating a
      // topic must not leave the Session empty or require a second send.
      await api<ChatMessage>(`/api/v1/workspaces/${selected.id}/chats/${chat.id}/messages`, {
        method: "POST",
        body: JSON.stringify({ role: "user", content: initialPrompt })
      });
      const [detail, chatItems] = await Promise.all([
        api<ChatDetail>(`/api/v1/workspaces/${selected.id}/chats/${chat.id}`),
        api<Chat[]>(`/api/v1/workspaces/${selected.id}/chats`)
      ]);
      setChatDetail(detail);
      setChats(chatItems);
    });
  }

  async function archiveChat() {
    if (!selected || !activeChat) return;
    setBusy(true);
    try {
      await api(`/api/v1/workspaces/${selected.id}/chats/${activeChat}/archive`, { method: "PATCH" });
      const remaining = await api<Chat[]>(`/api/v1/workspaces/${selected.id}/chats`);
      setChats(remaining);
      setChatDetail(null);
      setActiveChat(remaining[0]?.id ?? "");
      setMobileConversationOpen(false);
    } catch (cause) { setError(cause instanceof Error ? cause.message : "Could not archive session."); }
    finally { setBusy(false); }
  }

  async function toggleChatLike(chatId: string) {
    if (!selected) return;
    try {
      await api(`/api/v1/workspaces/${selected.id}/chats/${chatId}/like`, { method: "POST" });
      setChats(await api<Chat[]>(`/api/v1/workspaces/${selected.id}/chats`));
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "Could not update session reaction.");
    }
  }

  async function archiveChatById(chatId: string) {
    if (!selected) return;
    setBusy(true);
    try {
      await api(`/api/v1/workspaces/${selected.id}/chats/${chatId}/archive`, { method: "PATCH" });
      await refreshWorkspace(selected);
      if (activeChat === chatId) setMobileConversationOpen(false);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "Could not archive session.");
    } finally { setBusy(false); }
  }

  async function sendChatMessage(event: FormEvent<HTMLFormElement>) {
    if (!selected || !activeChat || !messageDraft.trim()) return;
    const prompt = messageDraft.trim();
    const optimistic: ChatMessage = {
      id: `optimistic-${Date.now()}`, chat_id: activeChat, role: "user", content: prompt,
      created_at: new Date().toISOString(), answered_by: null, index_status: "pending",
    };
    setSendingChats(current => ({ ...current, [activeChat]: true }));
    queryClient.setQueryData<ChatMessage[]>(queryKeys.chatMessages(user.uid, selected.id, activeChat), current => [...(current ?? chatMessages), optimistic]);
    queryClient.setQueryData<ChatDetail>(queryKeys.chat(user.uid, selected.id, activeChat), current => current ? { ...current, messages: [...current.messages, optimistic] } : current);
    try {
      await runForm(event, async () => {
        let saved: ChatMessage;
        try {
          saved = await api<ChatMessage>(`/api/v1/workspaces/${selected.id}/chats/${activeChat}/messages`, {
            method: "POST", body: JSON.stringify({ role: "user", content: prompt })
          });
        } catch (cause) {
          queryClient.setQueryData<ChatMessage[]>(queryKeys.chatMessages(user.uid, selected.id, activeChat), current => (current ?? []).filter(message => message.id !== optimistic.id));
          queryClient.setQueryData<ChatDetail>(queryKeys.chat(user.uid, selected.id, activeChat), current => current ? { ...current, messages: current.messages.filter(message => message.id !== optimistic.id) } : current);
          throw cause;
        }
        queryClient.setQueryData<ChatMessage[]>(queryKeys.chatMessages(user.uid, selected.id, activeChat), current => (current ?? []).map(message => message.id === optimistic.id ? saved : message));
        setMessageDraft("");
        // Refresh the durable Session state after intake; the WebSocket keeps
        // subsequent stage and agent updates flowing while execution continues.
        const [detail, chatItems] = await Promise.all([
          api<ChatDetail>(`/api/v1/workspaces/${selected.id}/chats/${activeChat}`),
          api<Chat[]>(`/api/v1/workspaces/${selected.id}/chats`)
        ]);
        setChatDetail(detail);
        setChats(chatItems);
      });
    } finally {
      setSendingChats(current => { const next = { ...current }; delete next[activeChat]; return next; });
    }
  }

  async function proposeMemory(event: FormEvent<HTMLFormElement>) {
    if (!selected || !activeChat || !memoryDraft.trim()) return;
    await runForm(event, async () => {
      await api<ProjectMemoryEntry>(`/api/v1/workspaces/${selected.id}/chats/${activeChat}/memory`, {
        method: "POST", body: JSON.stringify({ type: memoryType, text: memoryDraft.trim() })
      });
      setMemoryDraft("");
      setChatDetail(await api<ChatDetail>(`/api/v1/workspaces/${selected.id}/chats/${activeChat}`));
    });
  }

  async function saveMemoryEdit(entry: ProjectMemoryEntry) {
    if (!selected || !activeChat || !editMemoryDraft.trim()) return;
    setBusy(true);
    try {
      await api<ProjectMemoryEntry>(`/api/v1/workspaces/${selected.id}/chats/${activeChat}/memory/${entry.id}/edit`, {
        method: "POST", body: JSON.stringify({ text: editMemoryDraft.trim(), reason: entry.reason })
      });
      setEditingMemoryId("");
      setEditMemoryDraft("");
      setChatDetail(await api<ChatDetail>(`/api/v1/workspaces/${selected.id}/chats/${activeChat}`));
    } catch (cause) { setError(cause instanceof Error ? cause.message : "Memory edit failed."); }
    finally { setBusy(false); }
  }

  async function reviewMemory(entry: ProjectMemoryEntry, action: "approve" | "reject" | "delete") {
    if (!selected || !activeChat) return;
    setBusy(true);
    setError("");
    try {
      await api<ProjectMemoryEntry>(`/api/v1/workspaces/${selected.id}/chats/${activeChat}/memory/${entry.id}/${action}`, { method: "POST" });
      setChatDetail(await api<ChatDetail>(`/api/v1/workspaces/${selected.id}/chats/${activeChat}`));
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "Memory update failed.");
    } finally { setBusy(false); }
  }


  async function loadQoinVector() {
    if (!selected || !qoinSymbol.trim()) return;
    setBusy(true);
    setError("");
    setQoinNotice("");
    try {
      const snapshot = await queryClient.fetchQuery({
        queryKey: queryKeys.qoinVector(user.uid, selected.id, qoinSymbol.trim()),
        queryFn: () => api<QoinVectorSnapshot>(
          `/api/v1/workspaces/${selected.id}/memory/qoin-vector?symbol=${encodeURIComponent(qoinSymbol.trim())}`
        ),
      });
      setQoinVector(snapshot);
      setQoinNotice(`Loaded ${snapshot.symbol} · ${snapshot.vector.model_version}`);
      setHandover(null);
      setProgressiveContext(null);
    } catch (cause) {
     
      setError(cause instanceof Error ? cause.message : "Could not load the Qoin market vector.");
    } finally { setBusy(false); }
  }

  async function indexMemoryWithQoin(entry: ProjectMemoryEntry) {
    if (!selected || !activeChat || !qoinSymbol.trim()) return;
    setBusy(true);
    setError("");
    try {
      const receipt = await api<QoinMemoryIndexReceipt>(
        `/api/v1/workspaces/${selected.id}/chats/${activeChat}/memory-index/${entry.id}/qoin`,
        {
          method: "POST",
          body: JSON.stringify({
            symbol: qoinSymbol.trim(),
            visibility: "workspace_shared",
            tags: [entry.type, `symbol:${qoinSymbol.trim().toUpperCase()}`],
            dependency_ids: [],
            outcome_score: 0.5,
            evidence_score: 0.5
          })
        }
      );
      queryClient.setQueryData(queryKeys.qoinIndexStatus(user.uid, selected.id, activeChat, entry.id), receipt);
      setQoinNotice(`Indexed ${receipt.memory_id.slice(0, 8)} using ${receipt.symbol} at ${new Date(receipt.qoin_event_ts_ms).toLocaleString()} · available after the next hourly epoch.`);
      setError("");
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "Could not index this memory with Qoin.");
    } finally { setBusy(false); }
  }

  async function prepareAgentHandover() {
    if (!selected || !handoverAgentId) return;
    setBusy(true);
    setError("");
    try {
      const latestPrompt = chatMessages.filter(message => message.role === "user").slice(-1)[0]?.content.slice(0, 1000) ?? chatDetail?.chat.title ?? "Current session";
      if (!latestPrompt.trim()) throw new Error("Send a prompt in this chat before preparing agent context.");
      const result = await api<HandoverContext>(
        `/api/v1/workspaces/${selected.id}/agents/${handoverAgentId}/memory/handover`,
        {
          method: "POST",
          body: JSON.stringify({
            workspace_id: selected.id,
            agent_id: handoverAgentId,
            task_id: handoverTaskId || null,
            project_id: null,
            query_text: latestPrompt,
            heads: 2,
            tags: [],
            dependency_ids: [],
            pareto: { initial_share: 0.2, target_contribution_coverage: 0.8 }
          })
        }
      );
      setHandover(result);
      setProgressiveContext(null);
      const connectedContext = await api<AgentSessionMemoryContext>(
        `/api/v1/workspaces/${selected.id}/agents/${handoverAgentId}/memory-sessions/${result.session_id}/context`,
        {
          method: "POST",
          body: JSON.stringify({
            query_text: latestPrompt,
            heads: 2,
            tags: [],
            dependency_ids: [],
            limit: 10
          })
        }
      );
      setSessionContext(connectedContext);
      setProgressiveContext(connectedContext.progressive);
      queryClient.setQueryData(queryKeys.qoinRetrievalTrace(user.uid, selected.id, activeChat || result.session_id), {
        session_id: connectedContext.session_id,
        epoch_id: connectedContext.epoch_id,
        qkv_model_version: connectedContext.qkv_model_version,
        qoin_scoring_version: connectedContext.qoin_scoring_version,
        document_candidates_examined: connectedContext.document_candidates_examined,
        document_candidates_ranked: connectedContext.document_candidates_ranked,
        document_context_bytes_used: connectedContext.document_context_bytes_used,
        documents_truncated: connectedContext.documents_truncated,
        retrieved_at: Date.now(),
      });
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "Could not prepare agent memory context.");
    } finally { setBusy(false); }
  }

  async function retrieveMoreContext() {
    if (!selected || !handoverAgentId || !handover) return;
    setBusy(true);
    setError("");
    try {
      const latestPrompt = chatMessages.filter(message => message.role === "user").slice(-1)[0]?.content ?? chatDetail?.chat.title ?? "Current session";
      const result = await api<AgentSessionMemoryContext>(
        `/api/v1/workspaces/${selected.id}/agents/${handoverAgentId}/memory-sessions/${handover.session_id}/context`,
        {
          method: "POST",
          body: JSON.stringify({
            query_text: latestPrompt.slice(0, 1000),
            heads: 2,
            tags: [],
            dependency_ids: [],
            limit: 10
          })
        }
      );
      setSessionContext(result);
      setProgressiveContext(result.progressive);
      queryClient.setQueryData(queryKeys.qoinRetrievalTrace(user.uid, selected.id, activeChat || handover.session_id), {
        session_id: result.session_id,
        epoch_id: result.epoch_id,
        qkv_model_version: result.qkv_model_version,
        qoin_scoring_version: result.qoin_scoring_version,
        document_candidates_examined: result.document_candidates_examined,
        document_candidates_ranked: result.document_candidates_ranked,
        document_context_bytes_used: result.document_context_bytes_used,
        documents_truncated: result.documents_truncated,
        retrieved_at: Date.now(),
      });
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "Could not retrieve additional context.");
    } finally { setBusy(false); }
  }

  async function runForm(event: FormEvent<HTMLFormElement>, action: () => Promise<void>) {
    event.preventDefault();
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      await action();
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "The request failed.");
    } finally {
      setBusy(false);
    }
  }

  async function createWorkspace(event: FormEvent<HTMLFormElement>) {
    await runForm(event, async () => {
      const created = await api<Workspace>("/api/v1/workspaces", {
        method: "POST",
        body: JSON.stringify({ name: name.trim() })
      });
      setName("");
      await refreshWorkspaces();
      setSelected(created);
    });
  }

  async function createArtifact(event: FormEvent<HTMLFormElement>) {
    if (!selected) return;
    await runForm(event, async () => {
      await api<Artifact>(`/api/v1/workspaces/${selected.id}/artifacts`, {
        method: "POST",
        body: JSON.stringify({ title: artifactTitle.trim(), content: artifactContent.trim(), source_agent_id: null })
      });
      setArtifactTitle("");
      setArtifactContent("");
      await refreshWorkspace(selected);
    });
  }

  return (
    <WorkspaceView>
      <aside className="rail profile-sidebar">
        <div className="profile-identity">
          <div className="profile-avatar">{profile.photoURL ? <img src={profile.photoURL} alt="" /> : (profile.displayName || profile.email || "A").slice(0, 1).toUpperCase()}</div>
          <div className="profile-identity-copy"><strong>{profile.displayName || profile.email || "Future user"}</strong><small>{selected?.name ?? "Personal workspace"}</small></div>
          <span className="profile-presence" title="Signed in" />
        </div>
        <div className="profile-section"><span className="profile-section-label">WORKSPACE OVERVIEW</span><div className="profile-stat-grid">
          <div><strong>{agents.length}</strong><small>Agents</small></div><div><strong>{chats.length}</strong><small>Chats</small></div>
          <div><strong>{tasks.filter(task => task.status === "in_progress").length}</strong><small>Running</small></div><div><strong>{tasks.filter(task => task.status === "completed").length}</strong><small>Completed</small></div>
          <div><strong>{tasks.filter(task => task.status === "offered" || task.status === "acknowledged").length}</strong><small>Queued</small></div><div><strong>{artifacts.length}</strong><small>Artifacts</small></div>
        </div></div>
        <div className="profile-section"><span className="profile-section-label">MEMORY & CONTEXT</span><div className="profile-metric"><span>Selected session approved memory entries</span><strong>{(chatDetail?.memory.filter(entry => entry.status === "approved").length ?? 0)}</strong></div><div className="profile-metric"><span>Selected session resume brief</span><strong>{(chatDetail?.resume_brief ? 1 : 0)}</strong></div><div className="profile-metric"><span>Session turns across active sessions</span><strong>{chats.reduce((total, chat) => total + chat.message_count, 0)}</strong></div></div>
        <div className="profile-section"><span className="profile-section-label">EXECUTION & HEALTH</span><div className="profile-metric"><span>Awaiting review</span><strong>{tasks.filter(task => task.status === "review_required" || task.status === "submitted").length}</strong></div><div className="profile-metric"><span>Rejected / cancelled</span><strong>{tasks.filter(task => task.status === "rejected" || task.status === "cancelled").length}</strong></div><div className="profile-metric"><span>API status</span><strong>{health?.status === "ok" ? "Connected" : "Unavailable"}</strong></div><div className="profile-metric"><span>Storage</span><strong>{health?.storage === "persistent" ? "Persistent" : health?.storage ?? "Unknown"}</strong></div></div>
        <div className="profile-section"><span className="profile-section-label">WORKSPACE RESOURCES</span><div className="profile-metric"><span>Captured artifacts</span><strong>{artifacts.length}</strong></div><div className="profile-metric"><span>Total tasks</span><strong>{tasks.length}</strong></div><div className="profile-metric"><span>Active sessions</span><strong>{chats.length} active</strong></div></div>
        <div className="profile-section profile-activity"><span className="profile-section-label">RECENT WORK</span>{tasks.slice().sort((a,b)=>b.updated_at.localeCompare(a.updated_at)).slice(0,4).map(task => <div className="profile-activity-row" key={task.id}><span className={`activity-dot activity-${task.status}`} /><div><strong>{task.title}</strong><small>{task.status.replaceAll("_"," ")} · {new Date(task.updated_at).toLocaleDateString()}</small></div></div>)}{tasks.length === 0 && <p className="profile-empty">Task activity will appear here as work is assigned.</p>}</div>
        <div className="profile-bottom"><span>FUTURE WORKSPACE</span><small>Private · Google authenticated</small></div>
      </aside>
      <section className="content">
        <header className="topbar">
          <div className="topbar-brand"><img className="brand-mark" src="/funspot-app-icon.png" alt="Future" /><div><p className="eyebrow">FUTURE WORKSPACE</p><h1>{selected?.name ?? "Your workspace"}</h1></div></div>
          <div className="topbar-actions">{selected && <button type="button" className="topbar-action hub-switch" onClick={() => {setSelected(null);setActiveView("chats");}}>All workspaces</button>}<div className="notification-anchor"><button type="button" className="notification-bell" onClick={() => {setNotificationOpen(value => !value);void refreshNotifications();}} aria-label="Notifications">🔔{notificationUnread > 0 && <span>{notificationUnread}</span>}</button>{notificationOpen && <div className="notification-panel"><div className="notification-panel-header"><strong>Notifications</strong><button type="button" onClick={() => void markAllNotificationsRead()}>Mark all read</button></div>{notifications.map(item => <button type="button" className={item.read_at ? "notification-item read" : "notification-item"} key={item.id} onClick={() => void openNotification(item)}><strong>{item.title}</strong><span>{item.body}</span><small>{new Date(item.created_at).toLocaleString()}</small></button>)}{notifications.length === 0 && <p className="notification-empty">You are all caught up.</p>}</div>}</div><div className="status"><span className={health?.status === "ok" ? "pulse online" : "pulse"} />{health?.status === "ok" ? "Connected" : "API unavailable"}</div><div className="app-menu-anchor"><button type="button" className="topbar-action" onClick={() => setMenuOpen(value => !value)} aria-expanded={menuOpen}>Menu</button>{menuOpen && <div className="app-menu"><button type="button" onClick={() => {setActiveView("chats");setMobileConversationOpen(false);setMenuOpen(false);}}>Chats</button><button type="button" onClick={() => {setActiveView("explore");setMobileConversationOpen(false);setMenuOpen(false);}}>Explore agents</button><button type="button" className="mobile-only-add-agents" onClick={() => {setAvailableAgentsOpen(true);setMenuOpen(false);}}>Add agents</button><button type="button" onClick={() => {setProfileOpen(true);setMenuOpen(false);}}>Profile & workspace</button></div>}</div><button type="button" className="topbar-profile" onClick={() => setProfileOpen(true)} aria-label="Open profile">{profile.photoURL ? <img src={profile.photoURL} alt="" /> : (profile.displayName || profile.email || "A").slice(0,1).toUpperCase()}</button></div>
        </header>

        {!selected ? (
          <>
            <section className="intro">
              <div>
                <span className="kicker">YOUR FUTURE WORKSPACE</span>
                <h2>Give every agent the context it needs.</h2>
                <p>Capture work once. Hand it off with its evidence, decisions and history intact.</p>
              </div>
              <div className="orbit" aria-hidden="true">
                <span className="orbit-core">A</span>
                <span className="orbit-node node-a">A</span>
                <span className="orbit-node node-b">B</span>
                <span className="orbit-node node-c">↗</span>
              </div>
            </section>
            <section className="section-heading">
              <div><span className="kicker">START HERE</span><h2>Your workspaces</h2></div>
              <span className="count">{workspaces.length.toString().padStart(2, "0")} WORKSPACES</span>
            </section>
            <form className="create-card" onSubmit={createWorkspace}>
              <div className="create-icon">＋</div>
              <div className="create-copy">
                <label htmlFor="workspace-name">Create a Hub</label>
                <span>Start with a project, a problem, or a team of agents.</span>
              </div>
              <input id="workspace-name" value={name} onChange={event => setName(event.target.value)} placeholder="e.g. Funspot engineering" maxLength={120} required />
              <button disabled={!name.trim() || busy}>{busy ? "Creating…" : "Create workspace"}</button>
            </form>
            <div className="workspace-grid">
              {workspaces.map(workspace => (
                <button className="workspace-card workspace-button" key={workspace.id} onClick={() => setSelected(workspace)}>
                  <div className="card-top"><span className="project-glyph">{workspace.name.slice(0, 1).toUpperCase()}</span><span className="arrow">↗</span></div>
                  <h3>{workspace.name}</h3>
                  <p>Created {new Date(workspace.created_at).toLocaleDateString()}</p>
                  <div className="card-foot"><span>OPEN WORKSPACE</span><span className="quiet-dot" /></div>
                </button>
              ))}
              {workspaces.length === 0 && !error && (
                <div className="empty-state">
                  <div className="empty-symbol">◎</div>
                  <h3>Your first workspace starts here.</h3>
                  <p>Create a space for Funspot, Qoin, or any problem where multiple agents need to work together.</p>
                </div>
              )}
            </div>
          </>
        ) : (
          <>
            <div className="mobile-floating-home-nav"><HomeScreen activeTab={activeView} unreadCount={chats.reduce((total, chat) => total + chat.unread_count, 0)} onTabChange={tab => { setActiveView(tab); setMobileConversationOpen(false); }} /></div>
            {activeView === "chats" ? <SessionPanel><section className="panel chat-panel">
              <div className="panel-heading"><div><span className="kicker">04 · CONVERSATIONS</span><h3>Chats</h3></div><span className="count">{chats.length} CHATS</span></div>
              <div className={mobileConversationOpen ? "chat-layout mobile-conversation-open" : "chat-layout"}>
                <aside className="chat-sidebar">
                  <form className="stack-form" onSubmit={createChat}>
                    <label htmlFor="chat-title">New chat</label>
                    <input id="chat-title" value={chatTitle} onChange={event => setChatTitle(event.target.value)} placeholder="What are we working on?" maxLength={160} required />
                    <button disabled={!chatTitle.trim() || busy}>Create chat</button>
                  </form>
                  <div className="chat-list">
                    {chats.map(chat => {
                      const linkedTasks = tasks.filter(task => task.source_chat_id === chat.id);
                      const taskAgentNames = linkedTasks
                        .map(task => agents.find(agent => agent.id === task.assignee_agent_id)?.display_name)
                        .filter((value): value is string => Boolean(value));
                      const answeredBy = chat.last_message?.answered_by;
                      const messageAgentName = answeredBy
                        ? agents.find(agent => agent.id === answeredBy || agent.display_name === answeredBy)?.display_name ?? null
                        : null;
                      const involvedAgents = Array.from(new Set([...(chat.involved_agents ?? []), ...taskAgentNames, ...(messageAgentName ? [messageAgentName] : [])]));
                      const progress = linkedTasks.length ? Math.round(linkedTasks.reduce((sum, task) => sum + taskProgress(task.status), 0) / linkedTasks.length) : null;
                      return <SessionCard key={chat.id} session={chat} linkedTaskCount={linkedTasks.length} progress={progress} involvedAgents={involvedAgents} active={activeChat === chat.id} onOpen={() => { setActiveChat(chat.id); setMobileConversationOpen(true); }} onLike={() => void toggleChatLike(chat.id)} onArchive={() => void archiveChatById(chat.id)} />;
                    })}
                    {chats.length === 0 && <div className="chat-list-empty"><span className="chat-empty-mark">＋</span><strong>No chats yet</strong><p>Create a chat topic. Open it to enter its session and work with Future and its agents.</p></div>}
                  </div>
                </aside>
                <div className="chat-main">
                  {!chatDetail ? <div className="chat-welcome"><span className="chat-welcome-mark">✳</span><span className="kicker">YOUR CONVERSATIONS</span><h3>Open a chat.</h3><p>Choose a chat topic or create one. Opening it takes you into its session, where you message Future and coordinate agents.</p><div className="chat-welcome-note"><strong>{selected.name}</strong><span>Shared project Hub</span></div></div> : <>
                    <div className="chat-mobile-back"><button type="button" onClick={() => setMobileConversationOpen(false)}>← Chats</button></div><div className="chat-conversation-heading"><div><span className="kicker">SESSION · {selected.name}</span><h3>{chatDetail.chat.title}</h3><p>{chatMessages.length} {chatMessages.length === 1 ? "message" : "messages"} · Updated {new Date(chatDetail.chat.updated_at).toLocaleString()}</p></div><span className="chat-live-mark">●</span></div>
                    <div className="resume-brief"><div className="panel-heading"><span className="kicker">RESUME BRIEF · APPROVED MEMORY ONLY</span><button type="button" className="secondary" disabled={busy} onClick={() => void archiveChat()}>Archive session</button></div><p>{chatDetail.resume_brief || "No context yet. Add messages and approve useful memory to build a concise handoff."}</p></div>
                    {chatDetail.supervisor_runs?.length ? <details className="memory-section supervisor-run-activity">
                      <summary className="panel-heading"><div><span className="kicker">AGENT EXECUTION</span><h3>Work activity</h3></div><span className="count">{chatDetail.supervisor_runs.length} RUNS</span></summary>
                      {chatDetail.supervisor_runs.map(run => <article className="memory-item" key={run.id}>
                        <div><strong>{run.title}</strong><small> · {supervisorStatusLabel(run.status)} · repair {run.repair_rounds_used}/2</small></div>
                        <p>{run.objective}</p>
                        {chatDetail.chat.involved_agents?.length ? <div><strong>Assigned agents</strong><p>{chatDetail.chat.involved_agents.join(" · ")}</p></div> : null}
                        {run.assignment_notice ? <p>{run.assignment_notice}</p> : null}
                        {run.repair_feedback?.length ? <div><strong>Repair feedback</strong>{run.repair_feedback.map((reason, index) => <p key={index}>{reason}</p>)}</div> : null}
                        {run.previous_worker_results?.map((result, index) => <div key={result.worker_id}><strong>Previous worker {index + 1}</strong><p>{result.summary}</p></div>)}
                        {run.previous_deterministic_checks?.map(check => <p key={"previous-" + check.id}>{check.passed ? "✓" : "!"} Previous check: {check.id}</p>)}
                        {run.checklist_proposals.map((proposal, index) => <div key={proposal.writer_id}><strong>Planner {index + 1}</strong>{proposal.items.map(item => <p key={item.key}>{item.summary} — {item.acceptance_criteria.join("; ")}</p>)}</div>)}
                        {run.worker_results.map((result, index) => <div key={result.worker_id}><strong>Worker {index + 1}</strong><p>{result.summary}</p><small>{result.artifact_ids.length} saved artifacts</small></div>)}
                        {run.deterministic_checks.map(check => <p key={check.id}>{check.passed ? "✓" : "!"} {check.id}{check.evidence_uri ? " · " + check.evidence_uri : ""}</p>)}
                        {run.supervisor_debate?.length ? <div className="supervisor-debate"><strong>Two-agent supervisor debate</strong>{run.supervisor_debate.map((turn, index) => <div key={turn.round + "-" + turn.supervisor_id}><small>Round {turn.round} · Supervisor {index % 2 + 1} · {turn.supervisor_id}</small><p>{turn.response}</p></div>)}</div> : null}
                        {run.reviews.map((review, index) => <div key={review.supervisor_id}><strong>Final supervisor verdict {index + 1} · {review.verdict.replaceAll("_", " ")}</strong>{review.evidence.map((evidence, evidenceIndex) => <p key={evidenceIndex}>{evidence.observation}</p>)}</div>)}
                        {run.discussion_proposals?.map(proposal => <div key={proposal.node_id + "-" + proposal.round}><strong>Discussion · round {proposal.round} · {proposal.specialist_role.replaceAll("_", " ")}</strong>{proposal.interfaces_exposed.map(item => <p key={"ex-" + item}>Exposes: {item}</p>)}{proposal.interfaces_needed.map(item => <p key={"need-" + item}>Needs: {item}</p>)}{proposal.assumptions.map((item, itemIndex) => <p key={"assume-" + itemIndex}>Assumption: {item}</p>)}{proposal.conflicts.map((item, itemIndex) => <p key={"conflict-" + itemIndex}>Conflict: {item}</p>)}</div>)}
                        {run.contract ? <div className="supervisor-contract"><strong>Shared contract · v{run.contract.version}</strong>{run.contract.auth_model ? <p>Authentication: {run.contract.auth_model}</p> : null}{run.contract.endpoints.map(endpoint => <p key={endpoint.key}><strong>{endpoint.method} {endpoint.path}</strong> · {endpoint.key} · {endpoint.owner_role.replaceAll("_", " ")}</p>)}{run.contract.data_schema.map(schema => <p key={schema.name}>Schema {schema.name}: {schema.fields.map(field => field.name + (field.required ? " (required)" : "") + " · " + field.field_type).join(", ")}</p>)}{run.contract.naming_conventions.map((item, index) => <p key={"name-" + index}>Naming: {item}</p>)}{run.contract.open_conflicts.map((item, index) => <p key={"open-" + index}>Open conflict: {item}</p>)}{run.contract.resolutions.map(item => <p key={item.conflict_key}>Resolved {item.conflict_key}: {item.resolution} · {item.rationale}</p>)}</div> : null}
                        {run.planned_nodes?.map(node => node.deliverable ? <div key={node.id}><strong>Deliverable · {node.deliverable.key} · {node.specialist_role.replaceAll("_", " ")}</strong><p>{node.deliverable.summary}</p>{node.deliverable.acceptance_criteria.map((criterion, index) => <p key={index}>• {criterion}</p>)}</div> : null)}
                        {run.deliverable_verdicts?.map(verdict => <div key={verdict.node_id}><strong>Independent verdict · {verdict.deliverable_key}</strong><small> · artifact {verdict.artifact_id}</small>{verdict.criteria.map((criterion, index) => <p key={index}>{criterion.status.replaceAll("_", " ")} · {criterion.criterion}{criterion.evidence.map(evidence => " · " + evidence.observation).join("")}</p>)}</div>)}
                        {run.needs_human_report ? <p><strong>Human review required</strong> · {run.needs_human_report}</p> : null}
                        {run.decision ? <p><strong>{run.decision.outcome.replaceAll("_", " ")}</strong>{run.decision.reasons.length ? " · " + run.decision.reasons.join(" · ") : ""}</p> : null}
                      </article>)}
                    </details> : null}
                    <div className="chat-messages">{(chatSending || activeSupervisorRun) ? <div className="chat-progress" role="status" aria-live="polite"><span className="chat-progress-dots" aria-hidden="true"><i /><i /><i /></span><div className="chat-progress-copy"><strong>{progressLabel || "Future is working"}</strong><small>{activeSupervisorRun?.title ?? "Future is processing your message and coordinating the next step."}</small></div>{(chatDetail?.chat.involved_agents ?? []).slice(0, 3).map(identity => <AgentAvatar key={identity} identity={identity} size={28} />)}</div> : null}{chatMessages.map(message => <ChatMessageBubble key={message.id} message={message} />)}{liveDeltas.map(item => {
                      const identity = agents.find(agent => agent.id === item.agent_id);
                      const right = /planner|checker|arbiter|supervisor/.test(item.stage);
                      return <div key={item.id} className={`future-message-row ${right ? "is-right is-supervisor" : "is-left"} future-live-message`}>
                        {!right ? (identity?.avatar_url ? <img className="future-message-agent-avatar" src={identity.avatar_url} alt="" /> : <AgentAvatar identity={item.agent_id} size={30} />) : null}
                        <div className={`future-message-bubble ${right ? "bubble-right" : "bubble-left"}`}>
                          <div className="future-message-meta"><strong>{identity?.display_name ?? "Agent"}</strong><span>{item.stage.replaceAll("_", " ")} · Live</span></div>
                          <p>{item.content}</p>
                        </div>
                        {right ? (identity?.avatar_url ? <img className="future-message-agent-avatar" src={identity.avatar_url} alt="" /> : <AgentAvatar identity={item.agent_id} size={30} />) : null}
                      </div>;
                    })}{chatMessages.length === 0 && <div className="chat-first-message"><span>✳</span><h4>{chatDetail.chat.title}</h4><p>This session is ready. Send the first message to give your agents a shared starting point.</p></div>}</div>
                    <form className="chat-compose" onSubmit={sendChatMessage}><textarea value={messageDraft} onChange={event => setMessageDraft(event.target.value)} rows={3} maxLength={256000} placeholder="Write a message to this project session…" required /><button disabled={!messageDraft.trim() || chatSending}>Send prompt</button></form>
                    <div className="memory-section">
                      <div className="panel-heading"><div><span className="kicker">PROJECT MEMORY</span><h3>Review proposed knowledge</h3></div></div>
                      <form className="memory-compose" onSubmit={proposeMemory}><select value={memoryType} onChange={event => setMemoryType(event.target.value as ProjectMemoryEntry["type"])}><option value="decision">Decision</option><option value="fact">Fact</option><option value="constraint">Constraint</option><option value="open_task">Open task</option><option value="note">Note</option></select><input value={memoryDraft} onChange={event => setMemoryDraft(event.target.value)} placeholder="Capture a decision, fact, constraint or open task…" maxLength={4000} required /><button disabled={!memoryDraft.trim() || busy}>Propose memory</button></form>
                      {chatDetail.memory.map(entry => <article className="memory-item" key={entry.id}><div><strong>{entry.type.replaceAll("_", " ")}</strong><small> · {entry.status}</small></div>{editingMemoryId === entry.id ? <div className="memory-compose"><input value={editMemoryDraft} onChange={event => setEditMemoryDraft(event.target.value)} maxLength={4000} /><button type="button" disabled={busy || !editMemoryDraft.trim()} onClick={() => void saveMemoryEdit(entry)}>Save</button><button type="button" className="secondary" onClick={() => setEditingMemoryId("")}>Cancel</button></div> : <p>{entry.text}</p>}<div className="memory-actions">{entry.status === "proposed" && <><button type="button" disabled={busy} onClick={() => void reviewMemory(entry, "approve")}>Approve</button><button type="button" className="secondary" disabled={busy} onClick={() => void reviewMemory(entry, "reject")}>Reject</button></>}<button type="button" className="secondary" disabled={busy} onClick={() => { setEditingMemoryId(entry.id); setEditMemoryDraft(entry.text); }}>Edit</button><button type="button" className="secondary" disabled={busy || entry.status !== "approved"} onClick={() => void indexMemoryWithQoin(entry)}>Index with Qoin</button><button type="button" className="secondary" disabled={busy} onClick={() => void reviewMemory(entry, "delete")}>Delete</button></div></article>)}
                      {chatDetail.memory.length === 0 && <p className="muted">No project memory proposed yet. Only approved entries shape future resume briefs.</p>}
                    </div>
                  </>}
                </div>
              </div>
            </section></SessionPanel> : <ExploreScreen><section className="panel explore-panel">
              <div className="panel-heading"><div><span className="kicker">PUBLIC AGENT DISCOVERY</span><h3>Explore agents</h3></div>{!selectedExploreAgent && <label className="explore-sort">Sort <select value={exploreSort} onChange={event => setExploreSort(event.target.value as "recent" | "popular" | "discussed")}><option value="recent">Newest</option><option value="popular">Most liked</option><option value="discussed">Most discussed</option></select></label>}</div>
              {!selectedExploreAgent && <form className="explore-publish-form" onSubmit={publishExploreAgent}>
                <strong>Publish one of your agents</strong>
                <p>Publishing is explicit. Only the selected agent's public description and provider label are exposed; Chats, artifacts and memory remain private.</p>
                <div className="explore-publish-fields"><select value={publishAgentId} onChange={event => setPublishAgentId(event.target.value)} required><option value="">Choose your agent</option>{agents.map(agent => <option key={agent.id} value={agent.id}>{agent.display_name}</option>)}</select><input value={publishCategory} onChange={event => setPublishCategory(event.target.value)} placeholder="Category" maxLength={80} required /></div>
                <textarea value={publishDescription} onChange={event => setPublishDescription(event.target.value)} placeholder="Describe what this agent does and who it helps…" maxLength={4000} rows={3} required />
                <button disabled={busy || !publishAgentId || !publishDescription.trim()}>Publish agent</button>
              </form>}
              {selectedExploreAgent && <section className="explore-detail-heading">
                <button type="button" onClick={() => setSelectedExploreAgent(null)}>← Back to Explore</button>
                <span className="kicker">AGENT PROFILE</span>
                <h2>{selectedExploreAgent.title}</h2>
                <p>{selectedExploreAgent.description}</p>
                <div className="explore-agent-meta"><span>{selectedExploreAgent.category} · {selectedExploreAgent.provider}</span><span>{selectedExploreAgent.like_count} likes · {selectedExploreAgent.comment_count} community comments</span></div>
                <p>Community reputation is based on real member reactions and discussion. Comments are written by signed-in Future members.</p>
              </section>}
              <div className="explore-card-list">
                {(selectedExploreAgent ? [selectedExploreAgent] : exploreAgents).map(listing => {
                  const comments = exploreComments[listing.id] ?? [];
                  const roots = comments.filter(comment => !comment.parent_comment_id);
                  return <article className="explore-agent-card" key={listing.id}>
                    <button type="button" className="explore-agent-top" style={{width:"100%",textAlign:"left",border:0,background:"transparent",color:"inherit",cursor:"pointer"}} onClick={() => void openExploreAgent(listing)}><span className="chat-card-avatar">{listing.title.slice(0,1).toUpperCase()}</span><div><strong>{listing.title}</strong><small>{listing.category} · {listing.provider}</small></div><span className="agent-availability">Published</span></button>
                    <p>{listing.description}</p>
                    <div className="explore-agent-meta"><span>{listing.like_count} likes · {listing.comment_count} comments</span><span>Updated {new Date(listing.updated_at).toLocaleDateString()}</span></div>
                    {moderationOpenListing === listing.id && <div className="explore-moderation-list"><strong>Publisher moderation</strong>{(moderationReports[listing.id] ?? []).map(report => <div className="explore-moderation-item" key={report.id}><small>{report.status} · {new Date(report.created_at).toLocaleString()}</small><p>{report.reason}</p>{report.status === "pending" && <div className="explore-comment-actions"><button type="button" onClick={() => void resolveModerationReport(listing.id,report.id,"dismiss")} disabled={busy}>Dismiss</button>{report.comment_id && <button type="button" onClick={() => void resolveModerationReport(listing.id,report.id,"hide_comment")} disabled={busy}>Hide reported comment</button>}</div>}</div>)}{(moderationReports[listing.id] ?? []).length === 0 && <p>No reports for this listing.</p>}</div>}<div className="explore-social-actions"><button type="button" onClick={() => void openExploreAgent(listing)} disabled={busy}>View details</button><button type="button" onClick={() => void toggleExploreAction(`/api/v1/explore/agents/${listing.id}/like`)} disabled={busy}>{listing.is_liked ? "♥ Liked" : "♡ Like"}</button><button type="button" onClick={() => void toggleExploreAction(`/api/v1/explore/agents/${listing.id}/follow`)} disabled={busy}>{listing.is_following ? "Following" : "Follow"}</button><button type="button" onClick={() => void startExploreConversation(listing)} disabled={busy}>Start session</button>{listing.is_owner && <button type="button" onClick={() => void unpublishExploreAgent(listing)} disabled={busy}>Unpublish</button>}{listing.is_owner && <button type="button" onClick={() => {if(moderationOpenListing===listing.id){setModerationOpenListing(null);}else{void loadModerationReports(listing.id);}}} disabled={busy}>Moderate reports</button>}<button type="button" onClick={() => {setReportTarget({listingId:listing.id});setReportReason("");}}>Report</button><span>{listing.is_owner ? "Your listing" : "Public listing"}</span></div>
                    <div className="explore-discussion"><strong>Community discussion</strong>{reportTarget?.listingId === listing.id && <form className="explore-edit-form" onSubmit={event => {event.preventDefault();void submitExploreReport();}}><textarea value={reportReason} onChange={event => setReportReason(event.target.value)} placeholder="Why are you reporting this content?" rows={2}/><button disabled={busy || !reportReason.trim()}>Submit report</button><button type="button" onClick={() => setReportTarget(null)}>Cancel</button></form>}
                      {roots.map(comment => <div className="explore-comment" key={comment.id}>
                        <span className="explore-comment-avatar">A</span><div className="explore-comment-body"><div className="explore-comment-heading"><strong>{comment.author_label}</strong><small>{new Date(comment.created_at).toLocaleString()}</small></div>{editingCommentId === comment.id ? <form className="explore-edit-form" onSubmit={event => {event.preventDefault();void saveExploreComment(comment.id);}}><textarea value={editingCommentDraft} onChange={event => setEditingCommentDraft(event.target.value)} rows={3}/><button disabled={busy || !editingCommentDraft.trim()}>Save</button><button type="button" onClick={() => setEditingCommentId(null)}>Cancel</button></form> : <p>{comment.body}</p>}<div className="explore-comment-actions"><button type="button" onClick={() => void toggleCommentLike(comment.id)} disabled={busy}>{comment.is_liked ? "♥" : "♡"} {comment.like_count}</button><button type="button" onClick={() => setReplyTarget(replyTarget?.parentId === comment.id ? null : { listingId: listing.id, parentId: comment.id })}>Reply · {comment.reply_count}</button><button type="button" onClick={() => {setReportTarget({listingId:listing.id,commentId:comment.id});setReportReason("");}}>Report</button>{comment.is_mine && <><button type="button" onClick={() => {setEditingCommentId(comment.id);setEditingCommentDraft(comment.body);}}>Edit</button><button type="button" onClick={() => void deleteExploreComment(comment.id)} disabled={busy}>Delete</button></>}</div>
                          {comments.filter(reply => reply.parent_comment_id === comment.id).map(reply => <div className="explore-reply" key={reply.id}><div className="explore-comment-heading"><strong>{reply.author_label}</strong><small>{new Date(reply.created_at).toLocaleString()}</small></div>{editingCommentId === reply.id ? <form className="explore-edit-form" onSubmit={event => {event.preventDefault();void saveExploreComment(reply.id);}}><textarea value={editingCommentDraft} onChange={event => setEditingCommentDraft(event.target.value)} rows={2}/><button disabled={busy || !editingCommentDraft.trim()}>Save</button><button type="button" onClick={() => setEditingCommentId(null)}>Cancel</button></form> : <p>{reply.body}</p>}<button type="button" onClick={() => void toggleCommentLike(reply.id)} disabled={busy}>{reply.is_liked ? "♥" : "♡"} {reply.like_count}</button>{reply.is_mine && <span className="explore-own-actions"><button type="button" onClick={() => {setEditingCommentId(reply.id);setEditingCommentDraft(reply.body);}}>Edit</button><button type="button" onClick={() => void deleteExploreComment(reply.id)} disabled={busy}>Delete</button></span>}</div>)}
                          {replyTarget?.listingId === listing.id && replyTarget.parentId === comment.id && <form className="explore-reply-form" onSubmit={event => { event.preventDefault(); void submitExploreComment(listing.id, comment.id); }}><input value={exploreDrafts[listing.id] ?? ""} onChange={event => setExploreDrafts(current => ({...current,[listing.id]:event.target.value}))} placeholder="Write a reply…" maxLength={5000}/><button disabled={busy || !(exploreDrafts[listing.id] ?? "").trim()}>Reply</button></form>}
                        </div></div>)}
                      {roots.length === 0 && <p className="explore-no-comments">No community comments yet. Start the discussion.</p>}
                      {comments.length >= 50 && <button type="button" className="explore-load-more" onClick={() => void loadMoreExploreComments(listing.id)} disabled={busy}>Load more comments</button>}<form className="explore-comment-form" onSubmit={event => { event.preventDefault(); void submitExploreComment(listing.id); }}><input value={replyTarget?.listingId === listing.id ? "" : exploreDrafts[listing.id] ?? ""} onChange={event => setExploreDrafts(current => ({...current,[listing.id]:event.target.value}))} placeholder="Write a comment…" maxLength={5000}/><button disabled={busy || !(exploreDrafts[listing.id] ?? "").trim()}>Post</button></form>
                    </div>
                  </article>;
                })}
                {exploreAgents.length === 0 && <div className="chat-list-empty"><strong>No public agents yet</strong><p>Publish an agent from this workspace to make it discoverable to the Future community.</p></div>}
              </div>
            </section></ExploreScreen>}

            <section className="panel qoin-memory-panel">
              <div className="panel-heading">
                <div><span className="kicker">05 · QOIN × FUTURE</span><h3>Qoin market-state bridge</h3></div>
                <span className="count">QKV + QOIN VECTOR</span>
              </div>
              <p className="muted">Qoin's market vector remains a separate financial signal used when indexing market decisions. Agent handover and chat-history retrieval use embeddings generated from the actual session prompt, so market vectors never enter the memory embedding pipeline.</p>
              <div className="qoin-bridge-controls">
                <label>Market symbol<input value={qoinSymbol} onChange={event => { setQoinSymbol(event.target.value.toUpperCase());  setHandover(null); setProgressiveContext(null); setSessionContext(null); }} maxLength={32} placeholder="BTCUSDT" /></label>
                <button type="button" disabled={busy || !qoinSymbol.trim()} onClick={() => void loadQoinVector()}>{busy ? "Loading…" : "Load latest Qoin vector"}</button>
              </div>
              {qoinNotice && <p className="qoin-notice" role="status">{qoinNotice}</p>}
              {qoinVector && <div className="qoin-snapshot">
                <div className="qoin-snapshot-head"><strong>{qoinVector.symbol}</strong><span>Model {qoinVector.vector.model_version}</span><span>Signal {qoinVector.action.toUpperCase()}</span></div>
                <div className="qoin-features">{Object.entries(qoinVector.features).map(([name, value]) => <span key={name}>{name.replaceAll("_", " ")} <strong>{value.toFixed(3)}</strong></span>)}</div>
                <p>{qoinVector.reason}</p>
              </div>}
              <div className="handover-controls">
                <label>Receiving agent<select value={handoverAgentId} onChange={event => { setHandoverAgentId(event.target.value); setHandover(null); setProgressiveContext(null); }}><option value="">Choose an agent</option>{agents.map(agent => <option key={agent.id} value={agent.id}>{agent.display_name} · {agent.provider}</option>)}</select></label>
                <label>Optional task scope<select value={handoverTaskId} onChange={event => setHandoverTaskId(event.target.value)}><option value="">Workspace-wide context</option>{tasks.filter(task => task.assignee_agent_id === handoverAgentId).map(task => <option key={task.id} value={task.id}>{task.title}</option>)}</select></label>
                <button type="button" disabled={busy || !handoverAgentId || !chatMessages.some(message => message.role === "user" && message.content.trim())} onClick={() => void prepareAgentHandover()}>Prepare agent's first 20% context</button>
              </div>
              {handover && <div className="handover-result">
                <div className="panel-heading"><div><span className="kicker">PINNED MEMORY EPOCH {handover.epoch.epoch_number}</span><h4>Initial context loaded</h4></div><span className="count">{handover.initial.length} MEMORIES</span></div>
                <div className="qoin-coverage"><strong>{(handover.achieved_coverage * 100).toFixed(1)}%</strong><span>measured contribution coverage · {handover.deferred_count} deferred</span>{handover.budget_exhausted && <small>20% context budget reached before the 80% target.</small>}</div>
                {handover.initial.map(item => <details className="handover-memory" key={item.memory_id}><summary><strong>{item.source_kind}</strong><span>Attention {(item.attention_score * 100).toFixed(1)}%</span></summary><code>{item.payload_json}</code></details>)}
                <button type="button" className="secondary" disabled={busy || handover.deferred_count === 0} onClick={() => void retrieveMoreContext()}>Retrieve next 10 historical memories</button>
                {sessionContext && <div className="progressive-result">
                  <strong>Connected session context · {sessionContext.chat_history.length} historical chat hits · {sessionContext.documents.length} ranked memories</strong>
                  <small>Embedding {sessionContext.qkv_model_version} · Qoin scoring {sessionContext.qoin_scoring_version}</small>
                  {sessionContext.chat_history.map((hit, index) => <details className="handover-memory" key={hit.message_id ?? hit.chat_id + "-" + index}><summary>{hit.source_kind} · {(hit.attention * 100).toFixed(1)}% attention · {hit.role}</summary><code>{hit.content}</code></details>)}
                  {sessionContext.documents.map((item, index) => <details className="handover-memory" key={String((item.document as Record<string, unknown>).id ?? index)}><summary>Ranked memory · QKV {(item.qkv_attention_score * 100).toFixed(1)}%</summary><code>{JSON.stringify(item.document, null, 2)}</code>{item.qoin_reasons.map((reason, reasonIndex) => <small key={reasonIndex}>{reason}</small>)}</details>)}
                  {sessionContext.documents_truncated && <small>Memory context was bounded to {sessionContext.document_context_bytes_used} bytes.</small>}
                </div>}{progressiveContext && <div className="progressive-result"><strong>Progressive retrieval · {progressiveContext.memories.length} added · {progressiveContext.remaining_candidates} remaining</strong>{progressiveContext.memories.map(item => <details className="handover-memory" key={item.memory_id}><summary>{item.source_kind} · {(item.attention_score * 100).toFixed(1)}% attention</summary><code>{item.payload_json}</code></details>)}</div>}
              </div>}
            </section>

            <div className="workspace-columns">
              <section className="panel">
                <div className="panel-heading"><div><span className="kicker">01 · PARTICIPANTS</span><h3>Agents</h3></div><span className="count">{agents.length}</span></div>
                <p className="muted">Future discovers, qualifies and assigns agents automatically. Manual registration and assignment are disabled.</p>
                <div className="item-list">
                  {agents.map(agent => <div className="agent-item" key={agent.id}><AgentAvatar identity={agent.id} size={34} /><div><strong>{agent.display_name}</strong><small>{agent.provider} · registry profile</small></div></div>)}
                  {agents.length === 0 && <p className="muted">The approved agent pool is populated automatically by Future.</p>}
                </div>
              </section>

              <section className="panel">
                <div className="panel-heading"><div><span className="kicker">02 · SHARED KNOWLEDGE</span><h3>Artifacts</h3></div><span className="count">{artifacts.length}</span></div>
                <form className="stack-form" onSubmit={createArtifact}>
                  <label htmlFor="artifact-title">Artifact title</label>
                  <input id="artifact-title" value={artifactTitle} onChange={event => setArtifactTitle(event.target.value)} placeholder="e.g. Bug investigation notes" maxLength={200} required />
                  <label htmlFor="artifact-content">Captured content</label>
                  <textarea id="artifact-content" value={artifactContent} onChange={event => setArtifactContent(event.target.value)} placeholder="Paste the relevant response, findings, or project context…" maxLength={512000} rows={4} required />
                  <button disabled={!artifactTitle.trim() || !artifactContent.trim() || busy}>{busy ? "Saving…" : "Capture artifact"}</button>
                </form>
                <div className="item-list">
                  {artifacts.map(artifact => <details className="artifact-item" key={artifact.id}><summary><strong>{artifact.title}</strong><small>{new Date(artifact.captured_at).toLocaleString()}</small></summary><p>{artifact.content}</p></details>)}
                  {artifacts.length === 0 && <p className="muted">Captured outputs and evidence will appear here.</p>}
                </div>
              </section>
            </div>

            <section className="panel task-panel">
              <div className="panel-heading"><div><span className="kicker">03 · AUTONOMOUS WORK</span><h3>Execution activity</h3></div><span className="count">{tasks.length} RECORDS</span></div>
              <p className="muted">Describe the outcome you want in a Session. Future plans the work, selects qualified specialists after supervisor approval and verifies the deliverables. Manual task assignment and handoffs are disabled.</p>
              <div className="task-list">
                {tasks.map(task => {
                  const assigneeAgent = agents.find(agent => agent.id === task.assignee_agent_id);
                  return <article className="task-card" key={task.id}>
                    <div className="task-card-head"><div><span className="kicker">TASK · V{task.version}</span><h4>{task.title}</h4></div><span className={`task-status status-${task.status}`}>{task.status.replaceAll("_", " ")}</span></div>
                    <p>{task.objective}</p>
                    <div className="task-meta"><span>Agent <strong>{assigneeAgent?.display_name ?? "Managed by Future"}</strong></span><span>{task.transitions.length} events</span></div>
                    {task.response_artifact_id && <p className="response-linked">Response artifact linked · {task.response_artifact_id.slice(0, 8)}</p>}
                    <details className="history"><summary>View execution history</summary>{task.transitions.map((transition, index) => <div className="history-row" key={index}><strong>{transition.to.replaceAll("_", " ")}</strong><span>{transition.note}</span><small>{new Date(transition.occurred_at).toLocaleString()}</small></div>)}</details>
                  </article>;
                })}
                {tasks.length === 0 && <div className="empty-state compact"><h3>No execution records yet.</h3><p>Send a meaningful objective in a Session to start autonomous execution.</p></div>}
              </div>
            </section>
          </>
        )}

        {error && <div className="error" role="alert">{error} <button className="retry" onClick={() => selected ? void refreshWorkspace(selected) : void refreshWorkspaces()}>Retry</button></div>}
        {availableAgentsOpen && <div className="agent-directory-overlay" role="dialog" aria-modal="true" aria-label="Available agents">
          <div className="agent-directory-sheet">
            <div className="agent-directory-heading"><div><strong>Available agents</strong><small>Qualified agents currently registered in this workspace.</small></div><button type="button" onClick={() => setAvailableAgentsOpen(false)}>Close</button></div>
            {agents.length ? agents.map(agent => <div className="agent-directory-row" key={agent.id}><AgentAvatar identity={agent.id} size={34} /><span><strong>{agent.display_name}</strong><small>{agent.provider}</small></span><button type="button" disabled title="Adding and assignment are disabled for now">Unavailable</button></div>) : <p className="muted">No workspace agents are registered. The global approved model catalogue is not currently exposed to the client.</p>}
            <p className="agent-directory-note">Adding and manual assignment are disabled for now.</p>
          </div>
        </div>}
        {profileOpen && <ProfileModal user={user} selected={selected} agents={agents} chats={chats} tasks={tasks} artifacts={artifacts} onClose={() => setProfileOpen(false)} onSignOut={onSignOut} onAvatarChange={changeProfilePhoto} avatarBusy={avatarBusy} /> }
        <footer><span>FUTURE</span><span>Context should travel with the work.</span><span>FOUNDATION BUILD · 0.1</span></footer>
        {health && health.storage !== "mongodb" && (
          <p className="dev-warning">MongoDB persistence is unavailable. Changes may not be retained; check the API connection before continuing.</p>
        )}
      </section>
    </WorkspaceView>
  );
}


function AuthGate() {
  const queryClient = useQueryClient();
  const previousUserId = useRef<string | null>(null);
  const [user, setUser] = useState(null as GoogleUser | null);
  const [ready, setReady] = useState(false);
  const [authError, setAuthError] = useState("");
  const [working, setWorking] = useState(false);

  useEffect(() => {
    const firebaseAuth = auth;
    if (!firebaseAuth) { setReady(true); return; }
    let active = true;
    const expireSession = () => {
      void clearPrivateCache(queryClient, webQueryPersister);
      previousUserId.current = null;
      setUser(null);
      setAuthError("Your Future session expired. Sign in again.");
      void firebaseSignOut(firebaseAuth);
    };
    window.addEventListener("future:auth-expired", expireSession);
    const unsubscribe = onAuthStateChanged(firebaseAuth, async current => {
      if (!active) return;
      if (!current) {
        if (previousUserId.current) await clearPrivateCache(queryClient, webQueryPersister);
        previousUserId.current = null;
        setUser(null);
        setReady(true);
        return;
      }
      if (previousUserId.current && previousUserId.current !== current.uid) {
        await clearPrivateCache(queryClient, webQueryPersister);
      }
      previousUserId.current = current.uid;
      if (!active) return;
      setUser({
        uid: current.uid,
        displayName: current.displayName,
        email: current.email,
        photoURL: current.photoURL
      });
      setAuthError("");
      setReady(true);
    });
    return () => {
      active = false;
      unsubscribe();
      window.removeEventListener("future:auth-expired", expireSession);
    };
  }, []);

  async function signIn() {
    const firebaseAuth = auth;
    if (!firebaseAuth) return;
    setWorking(true);
    setAuthError("");
    try {
      const provider = new GoogleAuthProvider();
      provider.setCustomParameters({ prompt: "select_account" });
      const result = await signInWithPopup(firebaseAuth, provider);
      setUser({
        uid: result.user.uid,
        displayName: result.user.displayName,
        email: result.user.email,
        photoURL: result.user.photoURL
      });
    } catch (cause) {
      setAuthError(cause instanceof Error ? cause.message : "Firebase sign-in failed.");
    } finally {
      setWorking(false);
    }
  }

  const signOutGoogle = async () => {
    await clearPrivateCache(queryClient, webQueryPersister);
    previousUserId.current = null;
    setUser(null);
    setAuthError("");
    const token = getRegisteredBrowserPushToken();
    if (token && auth?.currentUser) {
      try {
        await fetch(`${API_BASE_URL}/api/v1/notifications/devices`, {
          method: "DELETE",
          headers: {
            "Content-Type": "application/json",
            Authorization: `Bearer ${await auth.currentUser.getIdToken()}`
          },
          body: JSON.stringify({ token })
        });
      } catch {
        // Preserve sign-out availability when device cleanup is offline.
      }
    }
    if (auth) await firebaseSignOut(auth);
  };

  if (!ready) return <main className="auth-shell"><section className="auth-card"><p>Restoring your secure session…</p></section></main>;
  if (!auth) return <main className="auth-shell"><section className="auth-card"><h1>Firebase configuration required</h1><p>Set the VITE_FIREBASE_* environment variables, then restart Future.</p></section></main>;
  if (user) return <WorkspaceApp user={user} onSignOut={signOutGoogle} onProfileUpdated={updates => setUser(current => current ? { ...current, ...updates } : current)} />;
  return <main className="auth-shell"><section className="auth-card"><div className="auth-brand"><img className="auth-mark" src="/funspot-app-icon.png" alt="Future" /><span>FUTURE</span></div><p className="eyebrow">YOUR WORK, IN ONE PLACE</p><h1>Welcome to Future</h1><p className="auth-description">Continue securely with your Google account. Firebase manages your sign-in session.</p><button type="button" onClick={() => void signIn()} disabled={working}>{working ? "Connecting to Google…" : "Continue with Google"}</button>{authError && <p className="auth-error" role="alert">{authError}</p>}<p className="auth-footnote">By continuing, you agree to the Terms &amp; Conditions and Privacy Policy.</p></section></main>;
}
export default function App() { return <AuthGate />; }
