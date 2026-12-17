import { useEffect, useMemo, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { queryKeys } from "../../../../packages/cache/src/queryKeys";
import { futureQueryClient, invalidateCachesForMutation } from "../../../../packages/cache/src/queryClient";
import { clearPrivateCache } from "../../../../packages/cache/src/queryClient";
import { webQueryPersister } from "../../../../packages/cache/src/persistence/webPersister";
import type { FormEvent } from "react";
import WorkspaceView from "../views/WorkspaceView";
import SessionPanel from "./ChatsScreen";
import DiscoverScreen from "./DiscoverScreen";
import ProfileModal from "../modals/ProfileModal";
import AgentAvatar from "../views/AgentAvatar";
import SessionCard from "../views/SessionCard";
import { GuestArchivePreview } from "../components/GuestPreview";
import ChatMessageBubble from "../views/ChatMessageBubble";
import { useFutureTheme } from "../theme-provider";
type DiscoverServiceMatch = { id: string; display_name: string; headline?: string | null; bio?: string | null; avatar_url?: string | null; skills: string[]; services: string[]; location?: string | null; follower_count: number; is_following: boolean };
type DiscoverAgentMatch = { id: string; agent_id: string; title: string; provider: string; description: string; category: string; is_following: boolean };
const EMPTY_CHAT_TOPICS = [
  "Plan my day and prioritize what matters",
  "Help me build a weekly study plan",
  "Explain a difficult topic step by step",
  "Research an idea and summarize the evidence",
  "Draft a clear professional email",
  "Turn my notes into an organized document",
  "Help me plan a small business",
  "Compare options before I make a decision",
  "Create a realistic fitness routine",
  "Plan meals and a grocery list",
  "Help me learn a new skill",
  "Break a large project into manageable tasks",
  "Review and improve my CV",
  "Prepare me for a job interview",
  "Help me troubleshoot a technical problem",
  "Create a budget and savings plan",
  "Plan a trip within my budget",
  "Brainstorm ideas for a creative project",
  "Summarize a document I provide",
  "Help me prepare for an important meeting"
];
function extractProfessionalNeed(prompt: string): string | null {
  const normalized = prompt.toLowerCase();
  if (!/\b(?:need|looking for|find me|recommend|know|want|hire|book)\b/.test(normalized)) return null;
  const services: Array<[string, string[]]> = [["plumber", ["plumber", "plumbers", "plummer"]], ["doctor", ["doctor", "doctors", "physician"]], ["dentist", ["dentist", "dentists"]], ["tutor", ["tutor", "tutors", "teacher"]], ["electrician", ["electrician", "electricians"]], ["mechanic", ["mechanic", "mechanics"]], ["lawyer", ["lawyer", "lawyers", "advocate"]], ["designer", ["designer", "designers"]], ["developer", ["developer", "developers", "programmer"]], ["carpenter", ["carpenter", "carpenters"]], ["cleaner", ["cleaner", "cleaners"]], ["photographer", ["photographer", "photographers"]], ["accountant", ["accountant", "accountants"]], ["barber", ["barber", "barbers"]], ["tailor", ["tailor", "tailors"]], ["nurse", ["nurse", "nurses"]], ["therapist", ["therapist", "therapists"]], ["painter", ["painter", "painters"]], ["roofer", ["roofer", "roofers"]], ["welder", ["welder", "welders"]]];
  const known = services.find(([, aliases]) => aliases.some(alias => new RegExp(`\\b${alias}\\b`).test(normalized)))?.[0];
  if (known) return known;
  const ignored = new Set(["hey", "future", "need", "looking", "find", "recommend", "know", "want", "hire", "book", "for", "me", "a", "an", "the", "to", "in", "near", "around", "within", "someone", "somebody", "person", "people", "who", "can", "help", "with", "please", "good", "best", "reliable", "experienced", "professional", "my", "our", "and", "or", "is", "are"]);
  const terms = normalized.match(/[a-z][a-z'-]{2,}/g)?.filter(term => !ignored.has(term)).slice(0, 5) ?? [];
  return terms.length ? terms.join(" ") : null;
}
type GoogleUser = { uid: string; displayName: string | null; email: string | null; photoURL: string | null };
type LiveAgentDelta = { id: string; chat_id: string; run_id: string; agent_id: string; model_id: string; stage: string; node_id?: string | null; content: string; updated_at: string };
import { auth } from "../firebase";
import { getRegisteredBrowserPushToken, registerForBrowserPush } from "../firebase-messaging";
import { uploadProfilePhoto } from "../firebase-storage";
import { GoogleAuthProvider, onAuthStateChanged, signInWithCredential, signInWithPopup, signOut as firebaseSignOut, updateProfile } from "firebase/auth";
import { invoke, isTauri } from "@tauri-apps/api/core";
declare global { interface Window { google?: any } }


import { apiErrorFromResponse, normalizeClientError, reportClientError } from "../../../../packages/contracts/src/errors";
import type {
  Agent, Health, Workspace, Chat, ChatDetail, ChatMessage,
  Notification, NotificationPage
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
      && error.code === "GOOGLE_TOKEN_INVALID"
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

function isPlannerTranscriptStage(stage?: string | null): boolean {
  return /^(planner|planning|discussion|arbiter|checker|verification|verdict|supervisor|final_review|checklist)(?:_|$)/i.test(stage ?? "");
}

function WorkspaceApp({ user, onSignOut, onProfileUpdated }: { user: GoogleUser; onSignOut: () => void; onProfileUpdated: (updates: Partial<GoogleUser>) => void }) {
  const queryClient = useQueryClient();
  const { mode: themeMode, setMode: setThemeMode } = useFutureTheme();
  const nextThemeMode = themeMode === "dark" ? "light" : themeMode === "light" ? "system" : "dark";
  const themeModeLabel = themeMode === "dark" ? "Dark" : themeMode === "light" ? "Light" : "System";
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
  useEffect(() => {
    if (!selected && workspaces.length > 0) setSelected(workspaces[0]);
  }, [selected, workspaces]);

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
  const agents = agentsQuery.data ?? [];
  const chatsQuery = useQuery({ queryKey: queryKeys.chats(user.uid, selected?.id ?? "none"), queryFn: () => api<Chat[]>(`/api/v1/workspaces/${selected!.id}/chats`), enabled: Boolean(selected?.id) });
  const chats = chatsQuery.data ?? [];
  const allChatsQuery = useQuery<Chat[]>({
    queryKey: ["all-workspace-chats", user.uid],
    queryFn: async () => {
      const spaces = workspacesQuery.data ?? await api<Workspace[]>("/api/v1/workspaces");
      const grouped = await Promise.all(spaces.map(workspace =>
        api<Chat[]>(`/api/v1/workspaces/${workspace.id}/chats`)
      ));
      return grouped.flat().sort((left, right) =>
        new Date(right.updated_at).getTime() - new Date(left.updated_at).getTime()
      );
    },
    enabled: workspacesQuery.isSuccess,
  });
  const allChats = allChatsQuery.data ?? chats;
  const isNewUser = workspacesQuery.isSuccess && allChatsQuery.isSuccess && allChats.length === 0;
  useEffect(() => {
    const workspaceId = selected?.id;
    const workspaceChats = chatsQuery.data;
    if (!workspaceId || !workspaceChats) return;
    queryClient.setQueryData<Chat[]>(["all-workspace-chats", user.uid], current => {
      const items = current ?? [];
      return [...items.filter(chat => chat.workspace_id !== workspaceId), ...workspaceChats]
        .sort((left, right) => new Date(right.updated_at).getTime() - new Date(left.updated_at).getTime());
    });
  }, [selected?.id, chatsQuery.data, queryClient, user.uid]);
  const setChats = (updater: Chat[] | ((current: Chat[]) => Chat[])) => {
    const workspaceId = selected?.id;
    const update = (current: Chat[] | undefined) =>
      typeof updater === "function" ? updater(current ?? []) : updater;
    queryClient.setQueryData<Chat[]>(queryKeys.chats(user.uid, workspaceId ?? "none"), update);
    if (workspaceId) {
      queryClient.setQueryData<Chat[]>(["all-workspace-chats", user.uid], current => {
        const items = current ?? [];
        const workspaceItems = items.filter(chat => chat.workspace_id === workspaceId);
        const nextWorkspaceItems = update(workspaceItems);
        return [...items.filter(chat => chat.workspace_id !== workspaceId), ...nextWorkspaceItems]
          .sort((left, right) => new Date(right.updated_at).getTime() - new Date(left.updated_at).getTime());
      });
    }
  };
  const [profileOpen, setProfileOpen] = useState(false);
  const [menuOpen, setMenuOpen] = useState(false);
  const [sessionMenuOpen, setSessionMenuOpen] = useState(false);
  const [mobileConversationOpen, setMobileConversationOpen] = useState(false);
  const [activeTab, setActiveTab] = useState<"chats" | "discover">("chats");
  const [globalSearchQuery, setGlobalSearchQuery] = useState("");
  const visibleChats = useMemo(() => {
    const query = globalSearchQuery.trim().toLocaleLowerCase();
    return query ? allChats.filter(chat => chat.title.toLocaleLowerCase().includes(query)) : allChats;
  }, [allChats, globalSearchQuery]);
  const [serviceMatches, setServiceMatches] = useState<{ query: string; people: DiscoverServiceMatch[]; agents: DiscoverAgentMatch[] } | null>(null);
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
  const conversationMessages = chatMessages.filter(message => !(message.author && isPlannerTranscriptStage(message.author.stage)));
  const conversationDeltas = liveDeltas.filter(item => !isPlannerTranscriptStage(item.stage));
  const liveAgentPanes = conversationDeltas.reduce<Array<{ agent_id: string; model_id: string; stage: string; node_ids: string[]; content: string }>>((panes, item) => {
    const pane = panes.find(candidate => candidate.agent_id === item.agent_id && candidate.model_id === item.model_id);
    const responsibility = item.stage.replaceAll("_", " ");
    if (pane) {
      if (!pane.stage.split(" · ").includes(responsibility)) pane.stage += ` · ${responsibility}`;
      if (item.node_id && !pane.node_ids.includes(item.node_id)) pane.node_ids.push(item.node_id);
      pane.content += item.content;
    } else {
      panes.push({ agent_id: item.agent_id, model_id: item.model_id, stage: responsibility, node_ids: item.node_id ? [item.node_id] : [], content: item.content });
    }
    return panes;
  }, []);
  const [sendingChats, setSendingChats] = useState<Record<string, boolean>>({});
  const chatSending = Boolean(sendingChats[activeChat]);
  const activeSupervisorRun = [...(chatDetail?.supervisor_runs ?? [])].reverse().find(run =>
    ["collecting_checklists", "discussing", "ready_for_workers", "workers_running", "awaiting_checks", "awaiting_reviews", "repair_required"].includes(run.status)
  );
  const progressLabel = chatSending ? "Sending prompt" : activeSupervisorRun ? supervisorStatusLabel(activeSupervisorRun.status) : "";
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
  const [newChatOpen, setNewChatOpen] = useState(false);
  const [messageDraft, setMessageDraft] = useState("");
  const pendingMessageIdsRef = useRef(new Map<string, string>());
  const [health, setHealth] = useState<Health | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [avatarBusy, setAvatarBusy] = useState(false);
  async function refreshWorkspaces() {
    const [items, status] = await Promise.all([
      queryClient.fetchQuery({ queryKey: queryKeys.workspaces(user.uid), queryFn: () => api<Workspace[]>("/api/v1/workspaces") }),
      api<Health>("/health").catch(() => null)
    ]);
    if (status) setHealth(status);
    let availableWorkspaces = items;
    if (availableWorkspaces.length === 0) {
      const personal = await api<Workspace>("/api/v1/workspaces", {
        method: "POST",
        body: JSON.stringify({ name: "Personal" })
      });
      availableWorkspaces = [personal];
      queryClient.setQueryData(queryKeys.workspaces(user.uid), availableWorkspaces);
      void queryClient.invalidateQueries({ queryKey: ["all-workspace-chats", user.uid] });
    }
    setSelected(current => current ?? availableWorkspaces[0] ?? null);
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
    await Promise.all([
      queryClient.fetchQuery({ queryKey: queryKeys.agents(user.uid, workspace.id), queryFn: () => api<Agent[]>(`/api/v1/workspaces/${workspace.id}/agents`) })
    ]);
    const chatItems = await queryClient.fetchQuery({ queryKey: queryKeys.chats(user.uid, workspace.id), queryFn: () => api<Chat[]>(`/api/v1/workspaces/${workspace.id}/chats`) });
    setChats(chatItems);
    setActiveChat(current => current && chatItems.some(chat => chat.id === current) ? current : "");
    if (activeChat && !chatItems.some(chat => chat.id === activeChat)) setChatDetail(null);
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
        setMobileConversationOpen(true);
      }
    } else if (item.entity_type === "task" && item.workspace_id) {
      const workspace = workspaces.find(candidate => candidate.id === item.workspace_id);
      if (workspace) setSelected(workspace);
    } else {
      
    }
    await refreshNotifications();
  }

  async function markAllNotificationsRead() {
    await api("/api/v1/notifications/read-all", { method: "POST" });
    await refreshNotifications();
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
    if (selected) {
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
      const serviceNeed = extractProfessionalNeed(initialPrompt);
      setServiceMatches(null);
      setChatTitle("");
      setNewChatOpen(false);
      setChats(current => [chat, ...current]);
      setActiveChat(chat.id);
      setMobileConversationOpen(true);

      // The text used to start a Chat is also its first prompt. Creating a
      // topic must not leave the Session empty or require a second send.
      await api<ChatMessage>(`/api/v1/workspaces/${selected.id}/chats/${chat.id}/messages`, {
        method: "POST",
        body: JSON.stringify({ role: "user", content: initialPrompt, client_message_id: crypto.randomUUID() })
      });
      if (serviceNeed) {
        const [peopleResult, agentsResult] = await Promise.allSettled([
          api<DiscoverServiceMatch[]>(`/api/v1/explore/people/match?q=${encodeURIComponent(serviceNeed)}&limit=8`),
          api<DiscoverAgentMatch[]>(`/api/v1/explore/agents/match?q=${encodeURIComponent(serviceNeed)}&limit=8`)
        ]);
        setServiceMatches({
          query: serviceNeed,
          people: peopleResult.status === "fulfilled" ? peopleResult.value : [],
          agents: agentsResult.status === "fulfilled" ? agentsResult.value : []
        });
      }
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
      setActiveChat("");
      setSessionMenuOpen(false);
      setMobileConversationOpen(false);
    } catch (cause) { setError(cause instanceof Error ? cause.message : "Could not archive session."); }
    finally { setBusy(false); }
  }

  async function toggleChatLike(chat: Chat) {
    try {
      await api(`/api/v1/workspaces/${chat.workspace_id}/chats/${chat.id}/like`, { method: "POST" });
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: ["all-workspace-chats", user.uid] }),
        queryClient.invalidateQueries({ queryKey: queryKeys.chats(user.uid, chat.workspace_id) })
      ]);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "Could not update conversation like.");
    }
  }

  async function archiveChatById(chat: Chat) {
    try {
      await api(`/api/v1/workspaces/${chat.workspace_id}/chats/${chat.id}/archive`, { method: "PATCH" });
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: ["all-workspace-chats", user.uid] }),
        queryClient.invalidateQueries({ queryKey: queryKeys.chats(user.uid, chat.workspace_id) })
      ]);
      if (activeChat === chat.id) {
        setChatDetail(null);
        setActiveChat("");
        setMobileConversationOpen(false);
      }
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "Could not archive conversation.");
    }
  }

  async function sendChatMessage(event: FormEvent<HTMLFormElement>) {
    if (!selected || !activeChat || !messageDraft.trim()) return;
    const prompt = messageDraft.trim();
    const pendingKey = `${activeChat}:${prompt}`;
    const pendingMessageIds = pendingMessageIdsRef.current;
    const clientMessageId = pendingMessageIds.get(pendingKey) ?? crypto.randomUUID();
    pendingMessageIds.set(pendingKey, clientMessageId);
    const serviceNeed = extractProfessionalNeed(prompt);
    setServiceMatches(null);
    const optimistic: ChatMessage = {
      id: `optimistic-${clientMessageId}`, chat_id: activeChat, role: "user", content: prompt,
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
            method: "POST", body: JSON.stringify({ role: "user", content: prompt, client_message_id: clientMessageId })
          });
        } catch (cause) {
          queryClient.setQueryData<ChatMessage[]>(queryKeys.chatMessages(user.uid, selected.id, activeChat), current => (current ?? []).filter(message => message.id !== optimistic.id));
          queryClient.setQueryData<ChatDetail>(queryKeys.chat(user.uid, selected.id, activeChat), current => current ? { ...current, messages: current.messages.filter(message => message.id !== optimistic.id) } : current);
          throw cause;
        }
        queryClient.setQueryData<ChatMessage[]>(queryKeys.chatMessages(user.uid, selected.id, activeChat), current => (current ?? []).map(message => message.id === optimistic.id ? saved : message));
        setMessageDraft("");
        pendingMessageIdsRef.current.delete(pendingKey);
        if (serviceNeed) {
          const [peopleResult, agentsResult] = await Promise.allSettled([
            api<DiscoverServiceMatch[]>(`/api/v1/explore/people/match?q=${encodeURIComponent(serviceNeed)}&limit=8`),
            api<DiscoverAgentMatch[]>(`/api/v1/explore/agents/match?q=${encodeURIComponent(serviceNeed)}&limit=8`)
          ]);
          setServiceMatches({
            query: serviceNeed,
            people: peopleResult.status === "fulfilled" ? peopleResult.value : [],
            agents: agentsResult.status === "fulfilled" ? agentsResult.value : []
          });
        }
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



  return (
    <WorkspaceView>
      <aside className="rail profile-sidebar">
        <div className="profile-identity">
          <div className="profile-avatar">{profile.photoURL ? <img src={profile.photoURL} alt="" /> : (profile.displayName || profile.email || "A").slice(0, 1).toUpperCase()}</div>
          <div className="profile-identity-copy"><strong>{profile.displayName || "Future user"}</strong><small>{profile.email || "Personal account"}</small></div>
        </div>
        <nav className="desktop-primary-nav" aria-label="Primary navigation">
          <button type="button" className={activeTab === "chats" ? "active" : ""} onClick={() => { setActiveTab("chats"); setMobileConversationOpen(false); }}><span aria-hidden="true">▤</span>Chats</button>
          <button type="button" className={activeTab === "discover" ? "active" : ""} onClick={() => { setActiveTab("discover"); setMobileConversationOpen(false); }}><span aria-hidden="true">⌕</span>Discover</button>
        </nav>
        <button type="button" className="profile-sidebar-action" onClick={() => setProfileOpen(true)}>Profile & settings</button>
        <button type="button" className="profile-sidebar-action signout" onClick={onSignOut}>Sign out</button>
      </aside>
      <section className="content">
        {activeTab !== "discover" ? <header className={`topbar${mobileConversationOpen ? " mobile-conversation-topbar-hidden" : ""}`}>
          <div className="topbar-brand"><div><h1>Future</h1><p className="topbar-eyebrow">INTELLIGENCE SPACE</p></div></div>
          <input type="search" className="topbar-search-input" aria-label="Search Future" placeholder="Search" value={globalSearchQuery} onChange={event => setGlobalSearchQuery(event.target.value)} autoComplete="off" />
          <div className="topbar-actions">{activeTab === "chats" && !mobileConversationOpen ? <button type="button" className="chat-new-button topbar-new-chat" aria-label="New chat" title="New chat" onClick={() => setNewChatOpen(value => !value)}><svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 5v14M5 12h14" /></svg></button> : null}<div className="notification-anchor"><button type="button" className="notification-bell" onClick={() => {setNotificationOpen(value => !value);void refreshNotifications();}} aria-label="Notifications">🔔{notificationUnread > 0 && <span>{notificationUnread}</span>}</button>{notificationOpen && <div className="notification-panel"><div className="notification-panel-header"><strong>Notifications</strong><button type="button" onClick={() => void markAllNotificationsRead()}>Mark all read</button></div>{notifications.map(item => <button type="button" className={item.read_at ? "notification-item read" : "notification-item"} key={item.id} onClick={() => void openNotification(item)}><strong>{item.title}</strong><span>{item.body}</span><small>{new Date(item.created_at).toLocaleString()}</small></button>)}{notifications.length === 0 && <p className="notification-empty">You are all caught up.</p>}</div>}</div><div className="app-menu-anchor"><button type="button" className="topbar-profile" onClick={() => setMenuOpen(value => !value)} aria-label="Open profile menu" aria-expanded={menuOpen}>{profile.photoURL ? <img src={profile.photoURL} alt="" /> : (profile.displayName || profile.email || "A").slice(0,1).toUpperCase()}</button>{menuOpen && <div className="app-menu"><button type="button" disabled className="menu-item-disabled" title="Agent management is not available to ordinary users">Add agent</button><button type="button" onClick={() => { setThemeMode(nextThemeMode); setMenuOpen(false); }}>Appearance: {themeModeLabel}</button><button type="button" onClick={() => {setProfileOpen(true);setMenuOpen(false);}}>Profile & settings</button><button type="button" onClick={() => {setMenuOpen(false);onSignOut();}}>Sign out</button></div>}</div></div>
        </header> : null}

        {activeTab === "discover" ? <DiscoverScreen request={api} /> : !selected ? (
          <div className="chat-home-loading" aria-label="Loading conversations" />
        ) : (
          <>
          <SessionPanel><section className="panel chat-panel">
              
              <div className={`${mobileConversationOpen ? "chat-layout mobile-conversation-open" : "chat-layout"}${activeChat ? "" : " chat-home"}`}>
                <aside className="chat-sidebar">
                  {newChatOpen && <form className="chat-new-form" onSubmit={createChat}>
                    <input id="chat-title" aria-label="New conversation title" value={chatTitle} onChange={event => setChatTitle(event.target.value)} placeholder="Start a conversation…" maxLength={160} required autoFocus />
                    <button type="submit" aria-label="Create conversation" title="Create conversation" disabled={!chatTitle.trim() || busy}>
                      <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M5 12h14M13 5l7 7-7 7" /></svg>
                    </button>
                  </form>}
                  <div className="chat-list">
                    {visibleChats.map(chat => {
                      const targetWorkspace = workspaces.find(workspace => workspace.id === chat.workspace_id);
                      const involvedAgents = (chat.involved_agents ?? [])
                        .map(id => agents.find(agent => agent.id === id))
                        .filter((agent): agent is Agent => Boolean(agent));
                      return (
                        <SessionCard
                          key={chat.id}
                          session={chat}
                          involvedAgents={involvedAgents}
                          workspaceName={targetWorkspace?.name ?? "Future"}
                          active={activeChat === chat.id}
                          onOpen={() => { if (targetWorkspace) setSelected(targetWorkspace); setActiveChat(chat.id); setNewChatOpen(false); setMobileConversationOpen(true); setSessionMenuOpen(false); }}
                          onLike={() => { void toggleChatLike(chat); }}
                          onArchive={() => { void archiveChatById(chat); }}
                        />
                      );
                    })}
                    {allChats.length === 0 ? <div className="chat-list-empty"><p>No conversations yet.</p>{isNewUser ? <GuestArchivePreview onUse={topic => { setChatTitle(topic); setNewChatOpen(true); }} /> : null}<div className="chat-empty-topics">{EMPTY_CHAT_TOPICS.map(topic => <button key={topic} type="button" onClick={() => { setChatTitle(topic); setNewChatOpen(true); }}>{topic}</button>)}</div></div> : visibleChats.length === 0 ? <div className="chat-list-empty"><p>No matching conversations.</p></div> : null}
                  </div>
                </aside>
                <div className="chat-main">
                  <div className="mobile-chat-header">
                    <button type="button" className="mobile-chat-back" aria-label="Back to chats" onClick={() => { setMobileConversationOpen(false); setSessionMenuOpen(false); }}>‹</button>
                    <strong>{chatDetail?.chat.title ?? allChats.find(chat => chat.id === activeChat)?.title ?? ""}</strong>
                  </div>
                  {activeChat ? <div className="chat-session-menu">
                    <h2 className="chat-session-title">{chatDetail?.chat.title ?? allChats.find(chat => chat.id === activeChat)?.title ?? ""}</h2>
                    {chatDetail && <button type="button" className="chat-session-menu-trigger" aria-label="Conversation menu" aria-haspopup="menu" aria-expanded={sessionMenuOpen} onClick={() => setSessionMenuOpen(value => !value)}>
                      <svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="5" r="1.6" /><circle cx="12" cy="12" r="1.6" /><circle cx="12" cy="19" r="1.6" /></svg>
                    </button>}
                    {chatDetail && sessionMenuOpen && <div className="chat-session-menu-popover" role="menu">
                      <div className="chat-session-menu-details"><strong>{chatDetail.chat.title}</strong></div>
                      <button type="button" role="menuitem" disabled={busy} onClick={() => { setSessionMenuOpen(false); void archiveChat(); }}>Archive conversation</button>
                    </div>}
                  </div> : null}
                  {!chatDetail ? null : <>
                    <div className="chat-messages" role="log" aria-live="polite">
                      {conversationMessages.map(message => <ChatMessageBubble key={message.id} message={message} />)}
                      {serviceMatches ? <section className="discover-match-results" aria-live="polite">
                        <h3>Matches for “{serviceMatches.query}”</h3>
                        <h4>People</h4>
                        {serviceMatches.people.length ? serviceMatches.people.map(person => <article key={person.id}>
                          {person.avatar_url ? <img src={person.avatar_url} alt="" /> : <span className="discover-avatar-fallback">{person.display_name.slice(0,1).toUpperCase()}</span>}
                          <div><strong>{person.display_name}</strong><small>{person.headline || [...person.services, ...person.skills].slice(0,3).join(" · ") || "Future member"}{person.location ? ` · ${person.location}` : ""}</small></div>
                          <button type="button" onClick={() => void api(`/api/v1/explore/people/${person.id}/follow`, { method: "POST" }).then(() => setServiceMatches(current => current ? { ...current, people: current.people.map(item => item.id === person.id ? { ...item, is_following: !item.is_following } : item) } : current))}>{person.is_following ? "Following" : "Connect"}</button>
                        </article>) : <p>No opted-in public profiles matched.</p>}
                        <h4>AI agents</h4>
                        {serviceMatches.agents.length ? serviceMatches.agents.map(agent => <article key={agent.id}>
                          <span className="discover-avatar-fallback" aria-hidden="true">AI</span>
                          <div><strong>{agent.title}</strong><small>{agent.category} · {agent.provider} · {agent.description}</small></div>
                          <button type="button" onClick={() => void api(`/api/v1/explore/agents/${agent.id}/follow`, { method: "POST" }).then(() => setServiceMatches(current => current ? { ...current, agents: current.agents.map(item => item.id === agent.id ? { ...item, is_following: !item.is_following } : item) } : current))}>{agent.is_following ? "Following" : "Follow"}</button>
                        </article>) : <p>No published AI agents matched.</p>}
                        <button type="button" className="discover-match-open" onClick={() => { setActiveTab("discover"); setMobileConversationOpen(false); }}>Open Discover</button>
                      </section> : null}
                      {liveAgentPanes.map(pane => {
                        const identity = agents.find(agent => agent.id === pane.agent_id);
                        return <section key={`${pane.agent_id}:${pane.model_id}`} className="future-agent-pane" aria-label={`${identity?.display_name ?? "Agent"} live activity`}>
                          {identity?.avatar_url ? <img className="future-agent-pane-avatar" src={identity.avatar_url} alt="" /> : <AgentAvatar identity={pane.agent_id} size={38} />}
                          <div className="future-agent-pane-body">
                            <div className="future-agent-pane-heading"><strong>{identity?.display_name ?? "Agent"}</strong><span className="future-agent-typing"><i /> Typing</span></div>
                            <div className="future-agent-pane-detail"><span>MODEL</span><strong>{pane.model_id || "Not reported"}</strong></div>
                            <div className="future-agent-pane-detail"><span>RESPONSIBILITY</span><strong>{pane.stage}{pane.node_ids.length ? ` · ${pane.node_ids.join(", ")}` : ""}</strong></div>
                            <p>{pane.content}</p>
                          </div>
                        </section>;
                      })}
                      {conversationMessages.length === 0 && conversationDeltas.length === 0 ? <div className="chat-first-message"><h4>Start a conversation</h4><p>Send a message to Future.</p></div> : null}
                    </div>
                    <form className="chat-compose" onSubmit={sendChatMessage}>
                      <textarea aria-label="Message" value={messageDraft} onChange={event => setMessageDraft(event.target.value)} onKeyDown={event => { if (event.key === "Enter" && !event.shiftKey) { event.preventDefault(); event.currentTarget.form?.requestSubmit(); } }} rows={1} maxLength={256000} placeholder="Message…" required />
                      <button type="submit" className={progressLabel ? "is-progress" : ""} aria-label={progressLabel || "Send message"} title={progressLabel || "Send message"} aria-busy={Boolean(progressLabel)} disabled={!messageDraft.trim() || chatSending}>
                        {progressLabel ? <><span className="chat-send-spinner" aria-hidden="true" /><span className="chat-send-progress-label">{progressLabel}</span></> : <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M22 2 11 13" /><path d="m22 2-7 20-4-9-9-4 20-7Z" /></svg>}
                      </button>
                    </form>
                  </>}
                </div></div>
            </section></SessionPanel>
          </>
        )}

        {!mobileConversationOpen ? <nav className="mobile-primary-nav" aria-label="Primary navigation">
          <button type="button" aria-label="Chats" aria-current={activeTab === "chats" ? "page" : undefined} className={activeTab === "chats" ? "active" : ""} onClick={() => { setActiveTab("chats"); setMobileConversationOpen(false); }}><span aria-hidden="true">▤</span></button>
          <button type="button" aria-label="Discover" aria-current={activeTab === "discover" ? "page" : undefined} className={activeTab === "discover" ? "active" : ""} onClick={() => { setActiveTab("discover"); setMobileConversationOpen(false); }}><span aria-hidden="true">⌕</span></button>
        </nav> : null}
        {error && <div className="error" role="alert">{error} <button className="retry" onClick={() => selected ? void refreshWorkspace(selected) : void refreshWorkspaces()}>Retry</button></div>}
        {profileOpen && <ProfileModal user={user} onClose={() => setProfileOpen(false)} onSignOut={onSignOut} onAvatarChange={changeProfilePhoto} avatarBusy={avatarBusy} showGuestPreview={isNewUser} /> }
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
      let signedInUser;
      if (isTauri()) {
        const desktopClientId = import.meta.env.VITE_GOOGLE_DESKTOP_CLIENT_ID?.trim();
        if (!desktopClientId) {
          throw new Error("Desktop Google sign-in is not configured. Set VITE_GOOGLE_DESKTOP_CLIENT_ID to a Google OAuth client ID of type Desktop app, then rebuild Future.");
        }
        const googleIdToken = await invoke<string>("google_desktop_sign_in", { clientId: desktopClientId });
        const credential = GoogleAuthProvider.credential(googleIdToken);
        signedInUser = (await signInWithCredential(firebaseAuth, credential)).user;
      } else {
        const provider = new GoogleAuthProvider();
        provider.setCustomParameters({ prompt: "select_account" });
        signedInUser = (await signInWithPopup(firebaseAuth, provider)).user;
      }
      setUser({
        uid: signedInUser.uid,
        displayName: signedInUser.displayName,
        email: signedInUser.email,
        photoURL: signedInUser.photoURL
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
  return <main className="auth-shell"><section className="auth-card"><div className="auth-brand"><img className="auth-mark" src="/funspot-app-icon.png" alt="Future" /><span>Future</span></div><p className="eyebrow">YOUR WORK, IN ONE PLACE</p><h1>Welcome to Future</h1><p className="auth-description">Continue securely with your Google account. Firebase manages your sign-in session.</p><button type="button" onClick={() => void signIn()} disabled={working}>{working ? "Connecting to Google…" : "Continue with Google"}</button>{authError && <p className="auth-error" role="alert">{authError}</p>}<p className="auth-footnote">By continuing, you agree to the Terms &amp; Conditions and Privacy Policy.</p></section></main>;
}
export default function App() { return <AuthGate />; }
