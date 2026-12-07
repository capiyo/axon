import { useEffect, useMemo, useRef, useState } from "react";
import { AppState } from "react-native";
import NetInfo from "@react-native-community/netinfo";
import { useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import { queryKeys, mergeById } from "../../../packages/cache/src/queryKeys";
import { futureQueryClient, invalidateCachesForMutation } from "../../../packages/cache/src/queryClient";
import { clearPrivateCache } from "../../../packages/cache/src/queryClient";
import { nativeQueryPersister } from "../../../packages/cache/src/persistence/nativePersister";
import WorkspaceView from "../views/WorkspaceView";
import HomeScreen from "./HomeScreen";
import SessionPanel from "./ChatsScreen";
import ExploreScreen from "./ExploreScreen";
import NotificationsModal from "../modals/NotificationsModal";
import ProfileModal from "../modals/ProfileModal";
import SessionCard from "../views/SessionCard";
import AgentAvatar from "../views/AgentAvatar";
import {
  ActivityIndicator,
  Image,
  Pressable,
  Platform,
  SafeAreaView,
  ScrollView,
  StyleSheet,
  Text,
  TextInput,
  View
} from "react-native";
import { StatusBar } from "expo-status-bar";
import * as Notifications from "expo-notifications";
import * as ImagePicker from "expo-image-picker";
import type { FutureTheme } from "../../../packages/theme/src";
import { useFutureTheme } from "../theme-provider";
import { auth } from "../firebase";
import { getCurrentDevicePushToken, onFcmNotificationOpened, onFcmTokenRefresh, onForegroundFcmMessage, registerForPushNotifications } from "../push-notifications";
import { uploadProfilePhoto } from "../firebase-storage";
import { GoogleAuthProvider, onAuthStateChanged, signInWithCredential, signOut as firebaseSignOut, updateProfile } from "firebase/auth";
type GoogleUser = { uid: string; displayName: string | null; email: string | null; photoURL: string | null };
type LiveAgentDelta = { id: string; chat_id: string; run_id: string; agent_id: string; model_id: string; stage: string; node_id?: string | null; content: string; updated_at: string };
let handleAuthExpired: (() => void) | null = null;

import { useIdTokenAuthRequest } from "expo-auth-session/providers/google";
import * as WebBrowser from "expo-web-browser";

import { apiErrorFromResponse, normalizeClientError, reportClientError } from "../../../packages/contracts/src/errors";
import type { Agent, Artifact, Health, Task, Workspace, Chat, ChatDetail, ChatMessage, ProjectMemoryEntry, QoinVectorSnapshot, HandoverContext, ProgressiveMemoryContext, QoinMemoryIndexReceipt, QoinChatMessageIndexReceipt, ExploreAgent, ExploreComment, ModerationReport, Notification, NotificationPage } from "../../../packages/contracts/src";


WebBrowser.maybeCompleteAuthSession();

const API_BASE_URL = process.env.EXPO_PUBLIC_FUTURE_API_URL ?? "http://127.0.0.1:8080";


async function request<T>(path: string, init?: RequestInit): Promise<T> {
  // Wait for native Firebase persistence to restore the signed-in user before
  // issuing any protected request. An absent token must never become an
  // unauthenticated request to the API.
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
      await firebaseSignOut(firebaseAuth);
      handleAuthExpired?.();
    }
    reportClientError(`API request ${path}`, error);
    throw error;
  }
  if (init?.method) invalidateCachesForMutation(futureQueryClient, path, init.method);
  if (response.status === 204) return undefined as T;
  return response.json() as Promise<T>;
}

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

function ActionButton({ label, onPress, disabled = false, secondary = false }: {
  label: string;
  onPress: () => void;
  disabled?: boolean;
  secondary?: boolean;
}) {
  const { theme } = useFutureTheme();
  return (
    <Pressable onPress={onPress} disabled={disabled} style={{ borderRadius: 10, backgroundColor: secondary ? theme.color.surfaceRaised : theme.color.primary, paddingVertical: 12, paddingHorizontal: 14, alignItems: "center", marginVertical: 5, opacity: disabled ? 0.45 : 1 }}>
      <Text style={{ color: secondary ? theme.color.link : theme.color.primaryText, fontSize: 11, fontWeight: "800" }}>{label}</Text>
    </Pressable>
  );
}

function WorkspaceApp({ user, onSignOut, onProfileUpdated }: { user: GoogleUser; onSignOut: () => void; onProfileUpdated: (updates: Partial<GoogleUser>) => void }) {
  const { theme: futureTheme, resolvedMode } = useFutureTheme();
  const styles = useMemo(() => createStyles(futureTheme), [futureTheme]);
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
  const [health, setHealth] = useState<Health | null>(null);
  const workspacesQuery = useQuery({ queryKey: queryKeys.workspaces(user.uid), queryFn: () => request<Workspace[]>("/api/v1/workspaces") });
  const workspaces = workspacesQuery.data ?? [];
  const [selected, setSelected] = useState<Workspace | null>(null);

  // Native WebSocket stream follows app foreground and network reachability.
  useEffect(() => {
    const workspaceId = selected?.id;
    if (!workspaceId) return;
    let stopped = false;
    let active = AppState.currentState === "active";
    let online = true;
    let socket: WebSocket | null = null;
    let reconnectTimer: ReturnType<typeof setTimeout> | undefined;
    let attempt = 0;
    let lastSequence = 0;
    let invalidateTimer: ReturnType<typeof setTimeout> | undefined;
    const invalidateWorkspace = () => {
      if (invalidateTimer) clearTimeout(invalidateTimer);
      invalidateTimer = setTimeout(() => {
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
          const result = await request<{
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
    const scheduleReconnect = () => {
      if (stopped || !active || !online || reconnectTimer) return;
      const delay = Math.min(15000, 500 * (2 ** Math.min(attempt++, 5))) + Math.floor(Math.random() * 300);
      reconnectTimer = setTimeout(() => { reconnectTimer = undefined; void connect(); }, delay);
    };
    const connect = async () => {
      if (stopped || !active || !online) return;
      try {
        const ticket = await request<{ ticket: string }>(`/api/v1/workspaces/${workspaceId}/realtime/ticket`, { method: "POST" });
        if (stopped || !active || !online) return;
        const wsBase = API_BASE_URL.replace(/\/$/, "").replace(/^http:/, "ws:").replace(/^https:/, "wss:");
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
              queryClient.setQueryData<LiveAgentDelta[]>(key, (current: LiveAgentDelta[] | undefined) => {
                const items = current ?? [];
                const previous = items.find((item: LiveAgentDelta) => item.id === id);
                const next: LiveAgentDelta = {
                  id, chat_id: message.chat_id!, run_id: String(payload.run_id ?? ""),
                  agent_id: String(payload.agent_id ?? ""), model_id: String(payload.model_id ?? ""),
                  stage: String(payload.stage ?? "worker"), node_id: typeof payload.node_id === "string" ? payload.node_id : null,
                  content: (previous?.content ?? "") + String(payload.delta),
                  updated_at: new Date().toISOString(),
                };
                return previous ? items.map((item: LiveAgentDelta) => item.id === id ? next : item) : [...items, next];
              });
              return;
            }
            if (message.kind === "chat.agent.delta.clear" && message.workspace_id === workspaceId && message.chat_id) {
              const payload = message.payload ?? {};
              const key = ["chat-live-deltas", user.uid, message.chat_id];
              queryClient.setQueryData<LiveAgentDelta[]>(key, (current: LiveAgentDelta[] | undefined) => (current ?? []).filter((item: LiveAgentDelta) =>
                !(item.run_id === String(payload.run_id ?? "") && item.model_id === String(payload.model_id ?? "") && (payload.node_id == null || item.node_id === String(payload.node_id)))
              ));
              return;
            }
            if (message.kind === "chat.agent.message" && message.workspace_id === workspaceId && message.chat_id) {
              const payload = message.payload ?? {};
              const key = ["chat-live-deltas", user.uid, message.chat_id];
              queryClient.setQueryData<LiveAgentDelta[]>(key, (current: LiveAgentDelta[] | undefined) => (current ?? []).filter((item: LiveAgentDelta) =>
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
        socket.onclose = () => scheduleReconnect();
        socket.onerror = () => socket?.close();
      } catch {
        scheduleReconnect();
      }
    };
    const appStateSubscription = AppState.addEventListener("change", next => {
      active = next === "active";
      if (active && online) {
        if (!socket || socket.readyState === WebSocket.CLOSED) void connect();
      } else {
        if (reconnectTimer) clearTimeout(reconnectTimer);
        reconnectTimer = undefined;
        socket?.close();
      }
    });
    const unsubscribeNetwork = NetInfo.addEventListener(network => {
      online = Boolean(network.isConnected && network.isInternetReachable !== false);
      if (online && active) {
        if (!socket || socket.readyState === WebSocket.CLOSED) void connect();
      } else {
        if (reconnectTimer) clearTimeout(reconnectTimer);
        reconnectTimer = undefined;
        socket?.close();
      }
    });
    void connect();
    return () => {
      stopped = true;
      appStateSubscription.remove();
      unsubscribeNetwork();
      if (reconnectTimer) clearTimeout(reconnectTimer);
      if (invalidateTimer) clearTimeout(invalidateTimer);
      socket?.close();
    };
  }, [selected?.id, user.uid, queryClient]);
  const agentsQuery = useQuery({ queryKey: queryKeys.agents(user.uid, selected?.id ?? "none"), queryFn: () => request<Agent[]>(`/api/v1/workspaces/${selected!.id}/agents`), enabled: Boolean(selected?.id) });
  const artifactsQuery = useQuery({ queryKey: queryKeys.artifacts(user.uid, selected?.id ?? "none"), queryFn: () => request<Artifact[]>(`/api/v1/workspaces/${selected!.id}/artifacts`), enabled: Boolean(selected?.id) });
  const tasksQuery = useQuery({ queryKey: queryKeys.tasks(user.uid, selected?.id ?? "none"), queryFn: () => request<Task[]>(`/api/v1/workspaces/${selected!.id}/tasks`), enabled: Boolean(selected?.id) });
  const agents = agentsQuery.data ?? [];
  const artifacts = artifactsQuery.data ?? [];
  const tasks = tasksQuery.data ?? [];
  const chatsQuery = useQuery({ queryKey: queryKeys.chats(user.uid, selected?.id ?? "none"), queryFn: () => request<Chat[]>(`/api/v1/workspaces/${selected!.id}/chats`), enabled: Boolean(selected?.id) });
  const chats = chatsQuery.data ?? [];
  const setChats = (updater: Chat[] | ((current: Chat[]) => Chat[])) => {
    queryClient.setQueryData<Chat[]>(queryKeys.chats(user.uid, selected?.id ?? "none"), (current: Chat[] | undefined) =>
      typeof updater === "function" ? updater(current ?? []) : updater
    );
  };
  const [activeTab, setActiveTab] = useState<"chats" | "explore">("chats");
  const [quickChatOpen, setQuickChatOpen] = useState(false);
  const [profileOpen, setProfileOpen] = useState(false);
  const [availableAgentsOpen, setAvailableAgentsOpen] = useState(false);
  const [menuOpen, setMenuOpen] = useState(false);
  const [mobileChatOpen, setMobileChatOpen] = useState(false);
  const [exploreSort, setExploreSort] = useState<"recent" | "popular" | "discussed">("recent");
  const exploreAgentsQuery = useQuery({
    queryKey: queryKeys.exploreAgents(user.uid, exploreSort),
    queryFn: () => request<ExploreAgent[]>(`/api/v1/explore/agents?sort=${exploreSort}&limit=30&offset=0`),
    enabled: activeTab === "explore",
  });
  const exploreAgents = exploreAgentsQuery.data ?? [];
  const [selectedExploreAgent, setSelectedExploreAgent] = useState<ExploreAgent | null>(null);
  const exploreCommentQueries = useQueries({
    queries: exploreAgents.map(listing => ({
      queryKey: queryKeys.exploreComments(user.uid, listing.id),
      queryFn: () => request<ExploreComment[]>(`/api/v1/explore/agents/${listing.id}/comments?limit=50&offset=0`),
    })),
  });
  const exploreComments = Object.fromEntries(exploreAgents.map((listing, index) => [listing.id, exploreCommentQueries[index]?.data ?? []]));
  const setExploreComments = (updater: Record<string, ExploreComment[]> | ((current: Record<string, ExploreComment[]>) => Record<string, ExploreComment[]>)) => {
    const current = Object.fromEntries(exploreAgents.map((listing, index) => [listing.id, exploreCommentQueries[index]?.data ?? []]));
    const next = typeof updater === "function" ? updater(current) : updater;
    for (const [listingId, comments] of Object.entries(next)) {
      queryClient.setQueryData(queryKeys.exploreComments(user.uid, listingId), comments);
    }
  };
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
  const notificationsQuery = useQuery({ queryKey: queryKeys.notifications(user.uid), queryFn: () => request<NotificationPage>("/api/v1/notifications?limit=30&offset=0") });
  const notifications = notificationsQuery.data?.items ?? [];
  const notificationUnread = notificationsQuery.data?.unread_count ?? 0;
  const [notificationsOpen, setNotificationsOpen] = useState(false);
  const [activeChat, setActiveChat] = useState("");
  const chatDetailQuery = useQuery({
    queryKey: queryKeys.chat(user.uid, selected?.id ?? "none", activeChat || "none"),
    queryFn: async () => {
      const detail = await request<ChatDetail>(`/api/v1/workspaces/${selected!.id}/chats/${activeChat}`);
      queryClient.setQueryData(queryKeys.chatMessages(user.uid, selected!.id, activeChat), detail.messages);
      return detail;
    },
    enabled: Boolean(selected?.id && activeChat),
    // Agent messages are persisted into the originating Session as execution
    // progresses; refresh while the Session is open so mobile sees them live.
    refetchInterval: 2_500,
    refetchIntervalInBackground: false,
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
  const [expandedMessages, setExpandedMessages] = useState<Record<string, boolean>>({});
  const [memoryDraft, setMemoryDraft] = useState("");
  const [memoryType, setMemoryType] = useState<ProjectMemoryEntry["type"]>("note");
  const [editingMemoryId, setEditingMemoryId] = useState("");
  const [editMemoryDraft, setEditMemoryDraft] = useState("");
  const [workspaceName, setWorkspaceName] = useState("");
  const [artifactTitle, setArtifactTitle] = useState("");
  const [artifactContent, setArtifactContent] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [avatarBusy, setAvatarBusy] = useState(false);
  const [qoinSymbol, setQoinSymbol] = useState("BTCUSDT");
  const qoinVectorQuery = useQuery({
    queryKey: queryKeys.qoinVector(user.uid, selected?.id ?? "none", qoinSymbol.trim()),
    queryFn: () => request<QoinVectorSnapshot>(`/api/v1/workspaces/${selected!.id}/memory/qoin-vector?symbol=${encodeURIComponent(qoinSymbol.trim())}`),
    enabled: false,
  });
  const qoinVector = qoinVectorQuery.data ?? null;
  const setQoinVector = (value: QoinVectorSnapshot | null) => {
    const key = queryKeys.qoinVector(user.uid, selected?.id ?? "none", qoinSymbol.trim());
    if (value) queryClient.setQueryData(key, value);
    else queryClient.removeQueries({ queryKey: key, exact: true });
  };
  const [handoverAgentId, setHandoverAgentId] = useState("");
  type CachedQoinMemory = { handover: HandoverContext | null; progressive: ProgressiveMemoryContext | null; updatedAt: number };
  const qoinMemoryKey = queryKeys.qoinMemory(user.uid, selected?.id ?? "none", activeChat || "workspace");
  const qoinMemoryQuery = useQuery<CachedQoinMemory>({ queryKey: qoinMemoryKey, queryFn: async () => ({ handover: null, progressive: null, updatedAt: Date.now() }), enabled: false });
  const updateQoinMemory = (patch: Partial<CachedQoinMemory>) => queryClient.setQueryData<CachedQoinMemory>(qoinMemoryKey, (current: CachedQoinMemory | undefined) => ({ handover: null, progressive: null, ...(current ?? {}), ...patch, updatedAt: Date.now() }));
  const handover = qoinMemoryQuery.data?.handover ?? null;
  const progressiveContext = qoinMemoryQuery.data?.progressive ?? null;
  const setHandover = (value: HandoverContext | null) => updateQoinMemory({ handover: value });
  const setProgressiveContext = (value: ProgressiveMemoryContext | null) => updateQoinMemory({ progressive: value });
  const [qoinNotice, setQoinNotice] = useState("");

  async function refreshHome() {
    const [status, items] = await Promise.all([
      request<Health>("/health"),
      queryClient.fetchQuery({ queryKey: queryKeys.workspaces(user.uid), queryFn: () => request<Workspace[]>("/api/v1/workspaces") })
    ]);
    setHealth(status);
    setSelected(current => current ?? items[0] ?? null);
  }

  async function changeProfilePhoto() {
    const currentUser = auth?.currentUser;
    if (!currentUser) return;
    setAvatarBusy(true);
    setError("");
    try {
      const permission = await ImagePicker.requestMediaLibraryPermissionsAsync();
      if (!permission.granted) throw new Error("Allow photo-library access to choose a profile image.");
      const result = await ImagePicker.launchImageLibraryAsync({
        mediaTypes: ImagePicker.MediaTypeOptions.Images,
        allowsEditing: true,
        aspect: [1, 1],
        quality: 0.85
      });
      if (result.canceled || !result.assets[0]) return;
      const asset = result.assets[0];
      const uploaded = await uploadProfilePhoto(
        user.uid,
        asset.uri,
        asset.fileName ?? `future-avatar-${Date.now()}.jpg`,
        asset.mimeType ?? "image/jpeg"
      );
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
    const [agentItems, artifactItems, taskItems] = await Promise.all([
      queryClient.fetchQuery({ queryKey: queryKeys.agents(user.uid, workspace.id), queryFn: () => request<Agent[]>(`/api/v1/workspaces/${workspace.id}/agents`) }),
      queryClient.fetchQuery({ queryKey: queryKeys.artifacts(user.uid, workspace.id), queryFn: () => request<Artifact[]>(`/api/v1/workspaces/${workspace.id}/artifacts`) }),
      queryClient.fetchQuery({ queryKey: queryKeys.tasks(user.uid, workspace.id), queryFn: () => request<Task[]>(`/api/v1/workspaces/${workspace.id}/tasks`) })
    ]);
    const chatItems = await queryClient.fetchQuery({ queryKey: queryKeys.chats(user.uid, workspace.id), queryFn: () => request<Chat[]>(`/api/v1/workspaces/${workspace.id}/chats`) });
    setChats(chatItems);
    setActiveChat(current => current && chatItems.some(chat => chat.id === current) ? current : chatItems[0]?.id ?? "");
    if (activeChat && !chatItems.some(chat => chat.id === activeChat)) setChatDetail(null);
    if (!agentItems.some(agent => agent.id === handoverAgentId)) setHandoverAgentId(agentItems[0]?.id ?? "");
  }

  useEffect(() => {
    refreshHome().catch(cause => setError(cause instanceof Error ? cause.message : "API unavailable"));
  }, []);

  useEffect(() => {
    let active = true;
    const tokenRefresh = onFcmTokenRefresh(token => {
      if (!active) return;
      void request("/api/v1/notifications/devices", {
        method: "POST",
        body: JSON.stringify({
          token,
          platform: Platform.OS === "ios" ? "ios" : "android"
        })
      }).catch(cause => reportClientError("Background notification refresh or device registration", cause));
    });
    void registerForPushNotifications()
      .then(registration => {
        if (!active || !registration) return;
        return request("/api/v1/notifications/devices", {
          method: "POST",
          body: JSON.stringify(registration)
        });
      })
      .catch(() => undefined);
    return () => {
      active = false;
      tokenRefresh();
    };
  }, [user.uid]);

  async function refreshNotifications() {
    await queryClient.fetchQuery({
      queryKey: queryKeys.notifications(user.uid),
      queryFn: () => request<NotificationPage>("/api/v1/notifications?limit=30&offset=0"),
    });
  }

  useEffect(() => {
    const stopFcmListener = onForegroundFcmMessage(() => {
      void refreshNotifications().catch(() => undefined);
    });
    const stopFcmOpenListener = onFcmNotificationOpened(() => {
      void refreshNotifications()
        .then(() => setNotificationsOpen(true))
        .catch(() => undefined);
    });
    const received = Notifications.addNotificationReceivedListener(() => {
      void refreshNotifications().catch(() => undefined);
    });
    const responded = Notifications.addNotificationResponseReceivedListener(() => {
      void refreshNotifications().catch(() => undefined);
    });
    return () => {
      stopFcmListener();
      stopFcmOpenListener();
      received.remove();
      responded.remove();
    };
  }, [user.uid]);

  function openNotification(item: Notification) {
    void perform(async () => {
      await request(`/api/v1/notifications/${item.id}/read`, { method: "POST" });
      setNotificationsOpen(false);
      if (item.entity_type === "chat" && item.workspace_id) {
        const workspace = workspaces.find(candidate => candidate.id === item.workspace_id);
        if (workspace) {
          setSelected(workspace);
          setActiveChat(item.entity_id);
          setActiveTab("chats");
          setMobileChatOpen(true);
        }
      } else if (item.entity_type === "task" && item.workspace_id) {
        const workspace = workspaces.find(candidate => candidate.id === item.workspace_id);
        if (workspace) setSelected(workspace);
        setProfileOpen(true);
      } else {
        setActiveTab("explore");
      }
      await refreshNotifications();
    });
  }

  function markAllNotificationsRead() {
    void perform(async () => {
      await request("/api/v1/notifications/read-all", { method: "POST" });
      await refreshNotifications();
    });
  }

  function openExploreAgent(listing: ExploreAgent) {
    void perform(async () => {
      const detail = await queryClient.fetchQuery({
        queryKey: queryKeys.exploreAgent(user.uid, listing.id),
        queryFn: () => request<ExploreAgent>(`/api/v1/explore/agents/${listing.id}`),
      });
      setSelectedExploreAgent(detail);
    });
  }

  async function refreshExplore() {
    const listings = await queryClient.fetchQuery({
      queryKey: queryKeys.exploreAgents(user.uid, exploreSort),
      queryFn: () => request<ExploreAgent[]>(`/api/v1/explore/agents?sort=${exploreSort}&limit=30&offset=0`),
    });
    await Promise.all(listings.map(listing => queryClient.fetchQuery({
      queryKey: queryKeys.exploreComments(user.uid, listing.id),
      queryFn: () => request<ExploreComment[]>(`/api/v1/explore/agents/${listing.id}/comments?limit=50&offset=0`),
    })));
  }

  function loadMoreExploreComments(listingId: string) {
    const key = queryKeys.exploreComments(user.uid, listingId);
    const current = queryClient.getQueryData<ExploreComment[]>(key) ?? [];
    void perform(async () => {
      const next = await request<ExploreComment[]>(`/api/v1/explore/agents/${listingId}/comments?limit=50&offset=${current.length}`);
      queryClient.setQueryData<ExploreComment[]>(key, (cached: ExploreComment[] | undefined) => mergeById(cached, next, comment => comment.id));
    });
  }

  function publishExploreAgent() {
    if (!selected || !publishAgentId || !publishDescription.trim() || !publishCategory.trim()) return;
    void perform(async () => {
      await request(`/api/v1/workspaces/${selected.id}/agents/${publishAgentId}/publish`, {
        method: "POST",
        body: JSON.stringify({ description: publishDescription.trim(), category: publishCategory.trim() })
      });
      setPublishDescription("");
      await refreshExplore();
    });
  }

  function toggleExploreAction(path: string) {
    void perform(async () => {
      await request(path, { method: "POST" });
      await refreshExplore();
    });
  }

  function submitExploreComment(listingId: string, parentId: string | null = null) {
    const body = exploreDrafts[listingId]?.trim() ?? "";
    if (!body) return;
    void perform(async () => {
      await request(`/api/v1/explore/agents/${listingId}/comments`, {
        method: "POST",
        body: JSON.stringify({ body, parent_comment_id: parentId })
      });
      setExploreDrafts(current => ({ ...current, [listingId]: "" }));
      setReplyTarget(null);
      await refreshExplore();
    });
  }

  function loadModerationReports(listingId: string) {
    void perform(async () => {
      const reports = await queryClient.fetchQuery({
      queryKey: queryKeys.moderationReports(user.uid, listingId),
      queryFn: () => request<ModerationReport[]>(`/api/v1/explore/agents/${listingId}/reports?limit=50&offset=0`),
    });
      setModerationReports(current => ({ ...current, [listingId]: reports }));
      setModerationOpenListing(listingId);
    });
  }

  function resolveModerationReport(listingId: string, reportId: string, action: "dismiss" | "hide_comment") {
    void perform(async () => {
      await request(`/api/v1/explore/reports/${reportId}/resolve`, { method: "POST", body: JSON.stringify({ action }) });
      const reports = await request<ModerationReport[]>(`/api/v1/explore/agents/${listingId}/reports?limit=50&offset=0`);
      setModerationReports(current => ({ ...current, [listingId]: reports }));
      await refreshExplore();
    });
  }

  function submitExploreReport() {
    if (!reportTarget || !reportReason.trim()) return;
    void perform(async () => {
      await request("/api/v1/explore/reports", { method: "POST", body: JSON.stringify({ listing_id: reportTarget.listingId, comment_id: reportTarget.commentId ?? null, reason: reportReason.trim() }) });
      setReportTarget(null);
      setReportReason("");
    });
  }

  function saveExploreComment(commentId: string) {
    if (!editingCommentDraft.trim()) return;
    void perform(async () => {
      await request(`/api/v1/explore/comments/${commentId}`, { method: "PATCH", body: JSON.stringify({ body: editingCommentDraft.trim() }) });
      setEditingCommentId(null);
      setEditingCommentDraft("");
      await refreshExplore();
    });
  }

  function deleteExploreComment(commentId: string) {
    void perform(async () => {
      await request(`/api/v1/explore/comments/${commentId}`, { method: "DELETE" });
      await refreshExplore();
    });
  }

  function unpublishExploreAgent(listing: ExploreAgent) {
    void perform(async () => {
      await request(`/api/v1/workspaces/${listing.workspace_id}/agents/${listing.agent_id}/publish`, { method: "DELETE" });
      await refreshExplore();
    });
  }

  function startExploreConversation(listing: ExploreAgent) {
    if (!selected) return;
    void perform(async () => {
      const chat = await request<Chat>(`/api/v1/workspaces/${selected.id}/chats`, {
        method: "POST",
        body: JSON.stringify({ title: listing.title })
      });
      setChats(current => [chat, ...current]);
      setActiveChat(chat.id);
      setActiveTab("chats");
      setMobileChatOpen(true);
    });
  }

  useEffect(() => {
    refreshNotifications().catch(() => undefined);
  }, []);

  useEffect(() => {
    if (activeTab === "explore") {
      refreshExplore().catch(cause => setError(cause instanceof Error ? cause.message : "Could not load Explore."));
    }
  }, [activeTab, exploreSort, selected?.id]);

  useEffect(() => {
    if (selected) {
      setHandover(null);
      setProgressiveContext(null);
      setQoinNotice("");
      refreshWorkspace(selected).catch(cause => setError(cause instanceof Error ? cause.message : "Could not load workspace"));
    }
  }, [selected?.id]);

  useEffect(() => {
    if (!selected || !activeChat || !mobileChatOpen) { setChatDetail(null); return; }
    const workspaceId = selected.id;
    const chatId = activeChat;
    const refreshSession = async () => {
      await request(`/api/v1/workspaces/${workspaceId}/chats/${chatId}/read`, { method: "POST" });
      const [detail, items] = await Promise.all([
        queryClient.fetchQuery({ queryKey: queryKeys.chat(user.uid, workspaceId, chatId), queryFn: () => request<ChatDetail>(`/api/v1/workspaces/${workspaceId}/chats/${chatId}`) }),
        queryClient.fetchQuery({ queryKey: queryKeys.chats(user.uid, workspaceId), queryFn: () => request<Chat[]>(`/api/v1/workspaces/${workspaceId}/chats`) })
      ]);
      setChatDetail(detail);
      setChats(items);
    };
    void refreshSession()
      .catch(cause => setError(cause instanceof Error ? cause.message : "Could not load session"));
    // Keep the open Session synchronized with its persisted background run.
    const poll = setInterval(() => {
      void refreshSession().catch(cause => setError(cause instanceof Error ? cause.message : "Could not refresh session"));
    }, 5_000);
    return () => clearInterval(poll);
  }, [selected?.id, activeChat, mobileChatOpen]);

  function createChat() {
    if (!selected || !chatTitle.trim()) return;
    void perform(async () => {
      const chat = await request<Chat>(`/api/v1/workspaces/${selected.id}/chats`, {
        method: "POST", body: JSON.stringify({ title: chatTitle.trim() })
      });
      const initialPrompt = chatTitle.trim();
      setChatTitle("");
      setQuickChatOpen(false);
      setActiveTab("chats");
      setChats(current => [chat, ...current]);
      setActiveChat(chat.id);
      setMobileChatOpen(true);

      // Starting a Chat with text immediately posts that text and starts
      // the autonomous supervisor; no empty Session is left behind.
      await request<ChatMessage>(`/api/v1/workspaces/${selected.id}/chats/${chat.id}/messages`, {
        method: "POST",
        body: JSON.stringify({ role: "user", content: initialPrompt })
      });
      const [detail, items] = await Promise.all([
        request<ChatDetail>(`/api/v1/workspaces/${selected.id}/chats/${chat.id}`),
        request<Chat[]>(`/api/v1/workspaces/${selected.id}/chats`)
      ]);
      setChatDetail(detail);
      setChats(items);
    });
  }

  function archiveChat() {
    if (!selected || !activeChat) return;
    void perform(async () => {
      await request(`/api/v1/workspaces/${selected.id}/chats/${activeChat}/archive`, { method: "PATCH" });
      const remaining = await request<Chat[]>(`/api/v1/workspaces/${selected.id}/chats`);
      setChats(remaining);
      setChatDetail(null);
      setActiveChat(remaining[0]?.id ?? "");
      setMobileChatOpen(false);
    });
  }

  function sendChatMessage() {
    if (!selected || !activeChat || !messageDraft.trim()) return;
    const prompt = messageDraft.trim();
    const optimistic: ChatMessage = {
      id: `optimistic-${Date.now()}`, chat_id: activeChat, role: "user", content: prompt,
      created_at: new Date().toISOString(), answered_by: null, index_status: "pending",
    };
    setSendingChats(current => ({ ...current, [activeChat]: true }));
    queryClient.setQueryData<ChatMessage[]>(queryKeys.chatMessages(user.uid, selected.id, activeChat), (current: ChatMessage[] | undefined) => [...(current ?? chatMessages), optimistic]);
    queryClient.setQueryData<ChatDetail>(queryKeys.chat(user.uid, selected.id, activeChat), (current: ChatDetail | undefined) => current ? { ...current, messages: [...current.messages, optimistic] } : current);
    void perform(async () => {
      try {
        const saved = await request<ChatMessage>(`/api/v1/workspaces/${selected.id}/chats/${activeChat}/messages`, {
          method: "POST", body: JSON.stringify({ role: "user", content: prompt })
        });
        queryClient.setQueryData<ChatMessage[]>(queryKeys.chatMessages(user.uid, selected.id, activeChat), (current: ChatMessage[] | undefined) => (current ?? []).map((message: ChatMessage) => message.id === optimistic.id ? saved : message));
        setMessageDraft("");
        // The realtime stream and Session refreshes keep later agent stages visible.
        const [detail, items] = await Promise.all([
          request<ChatDetail>(`/api/v1/workspaces/${selected.id}/chats/${activeChat}`),
          request<Chat[]>(`/api/v1/workspaces/${selected.id}/chats`)
        ]);
        setChatDetail(detail);
        setChats(items);
      } catch (cause) {
        queryClient.setQueryData<ChatMessage[]>(queryKeys.chatMessages(user.uid, selected.id, activeChat), (current: ChatMessage[] | undefined) => (current ?? []).filter((message: ChatMessage) => message.id !== optimistic.id));
        queryClient.setQueryData<ChatDetail>(queryKeys.chat(user.uid, selected.id, activeChat), (current: ChatDetail | undefined) => current ? { ...current, messages: current.messages.filter((message: ChatMessage) => message.id !== optimistic.id) } : current);
        throw cause;
      }
    }).finally(() => setSendingChats(current => { const next = { ...current }; delete next[activeChat]; return next; }));
  }

  function toggleChatLike(chatId: string) {
    if (!selected) return;
    void perform(async () => {
      await request(`/api/v1/workspaces/${selected.id}/chats/${chatId}/like`, { method: "POST" });
      setChats(await request<Chat[]>(`/api/v1/workspaces/${selected.id}/chats`));
    });
  }

  function archiveChatById(chatId: string) {
    if (!selected) return;
    void perform(async () => {
      await request(`/api/v1/workspaces/${selected.id}/chats/${chatId}/archive`, { method: "PATCH" });
      const remaining = await request<Chat[]>(`/api/v1/workspaces/${selected.id}/chats`);
      setChats(remaining);
      if (activeChat === chatId) {
        setMobileChatOpen(false);
        setActiveChat(remaining[0]?.id ?? "");
      }
    });
  }

  function proposeMemory() {
    if (!selected || !activeChat || !memoryDraft.trim()) return;
    void perform(async () => {
      await request<ProjectMemoryEntry>(`/api/v1/workspaces/${selected.id}/chats/${activeChat}/memory`, {
        method: "POST", body: JSON.stringify({ type: memoryType, text: memoryDraft.trim() })
      });
      setMemoryDraft("");
      setChatDetail(await request<ChatDetail>(`/api/v1/workspaces/${selected.id}/chats/${activeChat}`));
    });
  }

  function changeMemory(entry: ProjectMemoryEntry, action: "reject" | "delete") {
    if (!selected || !activeChat) return;
    void perform(async () => {
      await request<ProjectMemoryEntry>(`/api/v1/workspaces/${selected.id}/chats/${activeChat}/memory/${entry.id}/${action}`, { method: "POST" });
      setChatDetail(await request<ChatDetail>(`/api/v1/workspaces/${selected.id}/chats/${activeChat}`));
    });
  }

  function saveMemoryEdit(entry: ProjectMemoryEntry) {
    if (!selected || !activeChat || !editMemoryDraft.trim()) return;
    void perform(async () => {
      await request<ProjectMemoryEntry>(`/api/v1/workspaces/${selected.id}/chats/${activeChat}/memory/${entry.id}/edit`, {
        method: "POST", body: JSON.stringify({ text: editMemoryDraft.trim(), reason: entry.reason })
      });
      setEditingMemoryId("");
      setEditMemoryDraft("");
      setChatDetail(await request<ChatDetail>(`/api/v1/workspaces/${selected.id}/chats/${activeChat}`));
    });
  }

  function approveMemory(entry: ProjectMemoryEntry) {
    if (!selected || !activeChat) return;
    void perform(async () => {
      await request<ProjectMemoryEntry>(`/api/v1/workspaces/${selected.id}/chats/${activeChat}/memory/${entry.id}/approve`, { method: "POST" });
      setChatDetail(await request<ChatDetail>(`/api/v1/workspaces/${selected.id}/chats/${activeChat}`));
    });
  }


  async function loadQoinVector() {
    if (!selected || !qoinSymbol.trim()) return;
    setQoinNotice("");
    await perform(async () => {
      const snapshot = await queryClient.fetchQuery({
        queryKey: queryKeys.qoinVector(user.uid, selected.id, qoinSymbol.trim()),
        queryFn: () => request<QoinVectorSnapshot>(
          `/api/v1/workspaces/${selected.id}/memory/qoin-vector?symbol=${encodeURIComponent(qoinSymbol.trim())}`
        ),
      });
      setQoinVector(snapshot);
      setQoinNotice(`Loaded ${snapshot.symbol} · ${snapshot.vector.model_version}`);
      setHandover(null);
      setProgressiveContext(null);
    });
  }

  async function indexChatMessageWithQoin(message: ChatMessage) {
    if (!selected || !activeChat || !qoinSymbol.trim()) return;
    await perform(async () => {
      const receipt = await request<QoinChatMessageIndexReceipt>(
        `/api/v1/workspaces/${selected.id}/chats/${activeChat}/messages/${message.id}/qoin-index`,
        {
          method: "POST",
          body: JSON.stringify({
            symbol: qoinSymbol.trim(),
            tags: [message.role, "source:chat_message", `symbol:${qoinSymbol.trim().toUpperCase()}`],
            dependency_ids: [],
            evidence_score: 0.5
          })
        }
      );
      queryClient.setQueryData(queryKeys.qoinIndexStatus(user.uid, selected.id, activeChat, message.id), receipt);
      setQoinNotice(`Indexed session turn ${receipt.message_id.slice(0, 8)} using ${receipt.symbol} at ${new Date(receipt.qoin_event_ts_ms).toLocaleString()}; available after the next hourly epoch.`);
    });
  }

  async function indexMemoryWithQoin(entry: ProjectMemoryEntry) {
    if (!selected || !activeChat || !qoinSymbol.trim()) return;
    await perform(async () => {
      const receipt = await request<QoinMemoryIndexReceipt>(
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
      setQoinNotice(`Indexed ${receipt.memory_id.slice(0, 8)} using ${receipt.symbol} at ${new Date(receipt.qoin_event_ts_ms).toLocaleString()}; available after the next hourly epoch.`);
    });
  }

  async function prepareAgentHandover() {
    if (!selected || !handoverAgentId || !qoinVector) return;
    await perform(async () => {
      const result = await request<HandoverContext>(
        `/api/v1/workspaces/${selected.id}/agents/${handoverAgentId}/memory-context`,
        {
          method: "POST",
          body: JSON.stringify({
            workspace_id: selected.id,
            agent_id: handoverAgentId,
            task_id: null,
            project_id: null,
            query: qoinVector.vector,
            heads: 2,
            tags: [`symbol:${qoinVector.symbol}`],
            dependency_ids: [],
            pareto: { initial_share: 0.2, target_contribution_coverage: 0.8 }
          })
        }
      );
      setHandover(result);
      setProgressiveContext(null);
      queryClient.setQueryData(queryKeys.qoinRetrievalTrace(user.uid, selected.id, activeChat || result.session_id), {
        session_id: result.session_id,
        epoch_id: result.epoch.id,
        document_candidates_examined: result.initial.length,
        deferred_count: result.deferred_count,
        achieved_coverage: result.achieved_coverage,
        budget_exhausted: result.budget_exhausted,
        retrieved_at: Date.now(),
      });
    });
  }

  async function retrieveMoreContext() {
    if (!selected || !handoverAgentId || !handover || !qoinVector) return;
    await perform(async () => {
      const result = await request<ProgressiveMemoryContext>(
        `/api/v1/workspaces/${selected.id}/agents/${handoverAgentId}/memory-sessions/${handover.session_id}/retrieve`,
        {
          method: "POST",
          body: JSON.stringify({
            query: qoinVector.vector,
            heads: 2,
            tags: [`symbol:${qoinVector.symbol}`],
            dependency_ids: [],
            limit: 10
          })
        }
      );
      setProgressiveContext(result);
      queryClient.setQueryData(queryKeys.qoinRetrievalTrace(user.uid, selected.id, activeChat || result.session_id), {
        session_id: result.session_id,
        remaining_candidates: result.remaining_candidates,
        retrieved_memory_count: result.memories.length,
        retrieved_at: Date.now(),
      });
    });
  }

  async function perform(action: () => Promise<void>) {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      await action();
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "The request failed");
    } finally {
      setBusy(false);
    }
  }

  function createWorkspace() {
    if (!workspaceName.trim()) return;
    void perform(async () => {
      const created = await request<Workspace>("/api/v1/workspaces", {
        method: "POST",
        body: JSON.stringify({ name: workspaceName.trim() })
      });
      setWorkspaceName("");
      await refreshHome();
      setSelected(created);
    });
  }

  function captureArtifact() {
    if (!selected || !artifactTitle.trim() || !artifactContent.trim()) return;
    void perform(async () => {
      await request<Artifact>(`/api/v1/workspaces/${selected.id}/artifacts`, {
        method: "POST",
        body: JSON.stringify({ title: artifactTitle.trim(), content: artifactContent.trim(), source_agent_id: null })
      });
      setArtifactTitle("");
      setArtifactContent("");
      await refreshWorkspace(selected);
    });
  }

  const profileContent = (
<>
              <View style={styles.screenHeading}><Pressable onPress={() => setProfileOpen(false)}><Text style={styles.back}>← Back</Text></Pressable><Text style={styles.screenTitle}>Profile & workspace</Text><Text style={styles.description}>{profile.email}</Text></View>
              <View style={styles.panel}>
                <View style={styles.profileIdentityMobile}>
                  {profile.photoURL ? <Image source={{uri:profile.photoURL}} style={styles.profileAvatarMobile}/> : <View style={styles.profileAvatarFallback}><Text style={styles.profileAvatarFallbackText}>{(profile.displayName || profile.email || "A").slice(0,1).toUpperCase()}</Text></View>}
                  <View style={{flex:1}}><Text style={styles.rowTitle}>{profile.displayName || profile.email || "Future user"}</Text><Text style={styles.rowMeta}>{selected?.name ?? "Personal workspace"}</Text></View>
                </View>
                <ActionButton label={avatarBusy ? "Uploading photo…" : "Change profile photo"} onPress={changeProfilePhoto} disabled={avatarBusy || busy}/>
                <View style={styles.mobileStatsGrid}>
                  <View style={styles.mobileStat}><Text style={styles.mobileStatValue}>{agents.length}</Text><Text style={styles.mobileStatLabel}>Agents</Text></View>
                  <View style={styles.mobileStat}><Text style={styles.mobileStatValue}>{chats.length}</Text><Text style={styles.mobileStatLabel}>Chats</Text></View>
                  <View style={styles.mobileStat}><Text style={styles.mobileStatValue}>{tasks.filter(task => task.status === "in_progress").length}</Text><Text style={styles.mobileStatLabel}>Running</Text></View>
                  <View style={styles.mobileStat}><Text style={styles.mobileStatValue}>{tasks.filter(task => task.status === "completed").length}</Text><Text style={styles.mobileStatLabel}>Completed</Text></View>
                  <View style={styles.mobileStat}><Text style={styles.mobileStatValue}>{tasks.filter(task => task.status === "offered" || task.status === "acknowledged").length}</Text><Text style={styles.mobileStatLabel}>Queued</Text></View>
                  <View style={styles.mobileStat}><Text style={styles.mobileStatValue}>{artifacts.length}</Text><Text style={styles.mobileStatLabel}>Artifacts</Text></View>
                </View>
                <View style={styles.profileMetricsMobile}>
                  <Text style={styles.fieldLabel}>MEMORY & CONTEXT</Text>
                  <Text style={styles.rowMeta}>Selected session approved memory entries · {(chatDetail?.memory.filter(entry=>entry.status==="approved").length ?? 0)}</Text>
                  <Text style={styles.rowMeta}>Session turns across active sessions · {chats.reduce((total,chat)=>total+chat.message_count,0)}</Text>
                  <Text style={styles.rowMeta}>Captured artifacts · {artifacts.length}</Text>
                  <Text style={styles.fieldLabel}>EXECUTION & HEALTH</Text>
                  <Text style={styles.rowMeta}>Awaiting review · {tasks.filter(task=>task.status==="review_required" || task.status==="submitted").length}</Text>
                  <Text style={styles.rowMeta}>Rejected / cancelled · {tasks.filter(task=>task.status==="rejected" || task.status==="cancelled").length}</Text>
                  <Text style={styles.rowMeta}>API · {health?.status === "ok" ? "Connected" : "Unavailable"}</Text>
                  <Text style={styles.rowMeta}>Storage · {health?.storage === "persistent" ? "Persistent" : health?.storage ?? "Unknown"}</Text>
                </View>
                <Text style={styles.fieldLabel}>AGENT NETWORK</Text>
                <Text style={styles.rowMeta}>Future discovers, qualifies and assigns agents automatically. Manual registration and assignment are disabled.</Text>
                {agents.map(agent => <View key={agent.id} style={styles.listRow}><AgentAvatar identity={agent.id} size={34} /><View style={{ flex: 1 }}><Text style={styles.rowTitle}>{agent.display_name}</Text><Text style={styles.rowMeta}>{agent.provider} · registry profile</Text></View></View>)}
                <Text style={styles.fieldLabel}>PUBLISH TO EXPLORE</Text>
                {agents.map(agent => <Pressable key={agent.id} onPress={() => setPublishAgentId(agent.id)} style={[styles.agentChoice,publishAgentId===agent.id && styles.agentChoiceActive]}><Text style={styles.rowTitle}>{agent.display_name} · {agent.provider}</Text><Text style={styles.rowMeta}>{publishAgentId===agent.id ? "Selected for publishing" : "Select to publish"}</Text></Pressable>)}
                <TextInput value={publishCategory} onChangeText={setPublishCategory} placeholder="Category" style={styles.input} maxLength={80}/>
                <TextInput value={publishDescription} onChangeText={setPublishDescription} placeholder="Public agent description…" style={[styles.input,styles.multiline]} multiline maxLength={4000}/>
                <ActionButton label="Publish selected agent" onPress={publishExploreAgent} disabled={!publishAgentId || !publishDescription.trim() || !publishCategory.trim() || busy} secondary/>
                <Text style={styles.fieldLabel}>CAPTURED CONTEXT</Text>
                <TextInput value={artifactTitle} onChangeText={setArtifactTitle} placeholder="Artifact title" style={styles.input}/>
                <TextInput value={artifactContent} onChangeText={setArtifactContent} placeholder="Capture findings and evidence…" style={[styles.input,styles.multiline]} multiline/>
                <ActionButton label="Capture artifact" onPress={captureArtifact} disabled={!artifactTitle.trim() || !artifactContent.trim() || busy}/>
                {artifacts.map(artifact => <View key={artifact.id} style={styles.listRow}><Text style={styles.rowTitle}>{artifact.title}</Text><Text style={styles.rowMeta}>{artifact.content}</Text></View>)}
                <Text style={styles.fieldLabel}>QOIN × FUTURE MEMORY CONTEXT</Text>
                <TextInput value={qoinSymbol} onChangeText={value => {setQoinSymbol(value.toUpperCase());setHandover(null);setProgressiveContext(null);}} placeholder="Market symbol (BTCUSDT)" autoCapitalize="characters" style={styles.input}/>
                <ActionButton label="Load latest Qoin vector" onPress={loadQoinVector} disabled={busy || !qoinSymbol.trim()} secondary/>
                {qoinVector ? <View style={styles.listRow}><Text style={styles.rowTitle}>{qoinVector.symbol} · {qoinVector.vector.model_version} · {qoinVector.action.toUpperCase()}</Text><Text style={styles.rowMeta}>{qoinVector.reason}</Text>{Object.entries(qoinVector.features).map(([key,value]) => <Text key={key} style={styles.rowMeta}>{key.replaceAll("_"," ")}: {value.toFixed(3)}</Text>)}</View> : <Text style={styles.muted}>Load a current market-state vector to prepare bounded historical context for an agent.</Text>}
                <Text style={styles.fieldLabel}>RECEIVING AGENT</Text>
                {agents.map(agent => <Pressable key={agent.id} onPress={() => {setHandoverAgentId(agent.id);setHandover(null);setProgressiveContext(null);}} style={[styles.agentChoice,handoverAgentId===agent.id && styles.agentChoiceActive]}><Text style={styles.rowTitle}>{agent.display_name} · {agent.provider}</Text></Pressable>)}
                <ActionButton label="Prepare first 20% context" onPress={prepareAgentHandover} disabled={busy || !qoinVector || !handoverAgentId || agents.length===0} secondary/>
                {handover ? <View style={styles.listRow}><Text style={styles.rowTitle}>Epoch {handover.epoch.epoch_number} · {handover.initial.length} initial memories</Text><Text style={styles.rowMeta}>{(handover.achieved_coverage*100).toFixed(1)}% contribution coverage · {handover.deferred_count} deferred</Text>{handover.initial.map(item => <View key={item.memory_id} style={styles.contextChoice}><Text style={styles.rowTitle}>{item.source_kind} · {(item.attention_score*100).toFixed(1)}%</Text><Text style={styles.rowMeta}>{item.payload_json}</Text></View>)}<ActionButton label="Retrieve next 10 historical memories" onPress={retrieveMoreContext} disabled={busy || handover.deferred_count===0} secondary/>{progressiveContext ? progressiveContext.memories.map(item => <View key={item.memory_id} style={styles.contextChoice}><Text style={styles.rowTitle}>{item.source_kind} · {(item.attention_score*100).toFixed(1)}%</Text><Text style={styles.rowMeta}>{item.payload_json}</Text></View>) : null}</View> : null}
                <Text style={styles.fieldLabel}>AUTONOMOUS EXECUTION</Text>
                <Text style={styles.rowMeta}>Describe the outcome in a Session. Future creates the plan, assigns qualified specialists after supervisor approval and verifies the deliverables. Manual task assignment is disabled.</Text>
                {tasks.map(task => <View key={task.id} style={styles.listRow}><Text style={styles.rowTitle}>{task.title}</Text><Text style={styles.rowMeta}>{task.status.replaceAll("_"," ")} · {task.transitions.length} persisted events</Text></View>)}
                {tasks.length === 0 ? <Text style={styles.rowMeta}>No execution records yet. Send a meaningful objective in a Session to begin.</Text> : null}
              </View>
            </>
  );

  return (
    <WorkspaceView style={styles.safe}>
      <StatusBar style={resolvedMode === "dark" ? "light" : "dark"} />
      <View style={styles.mobileRoot}>
        {!mobileChatOpen ? <View style={styles.mobileHeader}>
          <Pressable accessibilityRole="button" accessibilityLabel="Open Session workspace menu" accessibilityState={{ expanded: menuOpen }} onPress={() => setMenuOpen(value => !value)} style={styles.mobileMenuButton}><Text style={styles.mobileMenuIcon}>☰</Text></Pressable>
          <Image source={require("../assets/funspot-app-icon.png")} style={styles.mobileBrandMark} resizeMode="contain" />
          <View style={styles.mobileHeaderCopy}><Text style={styles.mobileBrand}>FUTURE</Text><Text style={styles.mobileWorkspace}>{selected?.name ?? "Your workspace"}</Text></View>
          <Pressable onPress={() => {setNotificationsOpen(true);void refreshNotifications();}} style={styles.mobileNotificationButton} accessibilityLabel="Notifications"><Text style={styles.mobileNotificationIcon}>🔔</Text>{notificationUnread > 0 ? <Text style={styles.mobileNotificationBadge}>{notificationUnread}</Text> : null}</Pressable>
          <Pressable onPress={() => setProfileOpen(true)} style={styles.mobileProfileButton} accessibilityLabel="Open profile">
            {profile.photoURL ? <Image source={{uri:profile.photoURL}} style={styles.mobileProfileImage}/> : <Text style={styles.mobileProfileInitial}>{(profile.displayName || profile.email || "A").slice(0,1).toUpperCase()}</Text>}
          </Pressable>
        </View> : null}

        <ScrollView contentContainerStyle={[styles.mobileContent, mobileChatOpen && chatDetail ? styles.chatScreenContent : null]} keyboardShouldPersistTaps="handled">
          {!selected ? (
            <View style={styles.panel}>
              <Text style={styles.panelTitle}>Create your workspace</Text>
              <Text style={styles.muted}>Start a private workspace for your agents and sessions.</Text>
              <TextInput value={workspaceName} onChangeText={setWorkspaceName} placeholder="Workspace name" style={styles.input}/>
              <ActionButton label="Create workspace" onPress={createWorkspace} disabled={!workspaceName.trim() || busy}/>
              {workspaces.map(workspace => <Pressable key={workspace.id} onPress={() => setSelected(workspace)} style={styles.workspaceRow}><Text style={styles.rowTitle}>{workspace.name}</Text></Pressable>)}
            </View>
          ) : (
            <>
            
            {activeTab === "explore" ? (
            <ExploreScreen>
              <View style={styles.screenHeading}><Text style={styles.eyebrow}>PUBLIC DISCOVERY</Text><Text style={styles.screenTitle}>{selectedExploreAgent ? "Agent details" : "Explore agents"}</Text><Text style={styles.description}>{selectedExploreAgent ? "Review this agent's capabilities and what the Future community says about it." : "Discover agents that their owners have deliberately published, and read the community discussion."}</Text></View>
              {selectedExploreAgent ? <View style={[styles.panel,{marginBottom:12}]}>
                <Pressable onPress={() => setSelectedExploreAgent(null)}><Text style={styles.back}>← Back to Explore</Text></Pressable>
                <Text style={styles.eyebrow}>AGENT PROFILE</Text>
                <Text style={styles.screenTitle}>{selectedExploreAgent.title}</Text>
                <Text style={styles.description}>{selectedExploreAgent.description}</Text>
                <Text style={styles.rowMeta}>{selectedExploreAgent.category} · {selectedExploreAgent.provider}</Text>
                <Text style={styles.rowMeta}>{selectedExploreAgent.like_count} likes · {selectedExploreAgent.comment_count} community comments</Text>
                <Text style={styles.muted}>Community reputation comes from member reactions and real discussion by signed-in Future members.</Text>
              </View> : null}
              {!selectedExploreAgent ? <View style={styles.exploreSortRow}>{([{value:"recent",label:"Newest"},{value:"popular",label:"Most liked"},{value:"discussed",label:"Discussed"}] as const).map(option => <Pressable key={option.value} onPress={() => setExploreSort(option.value)} style={[styles.exploreSortChip,exploreSort===option.value && styles.agentChoiceActive]}><Text style={styles.rowTitle}>{option.label}</Text></Pressable>)}</View> : null}
              {(selectedExploreAgent ? [selectedExploreAgent] : exploreAgents).map(listing => {
                const comments = exploreComments[listing.id] ?? [];
                const roots = comments.filter(comment => !comment.parent_comment_id);
                return <View key={listing.id} style={styles.exploreCardMobile}>
                  <Pressable onPress={() => openExploreAgent(listing)} style={styles.exploreCardHeader}><View style={styles.exploreAvatar}><Text style={styles.exploreAvatarText}>{listing.title.slice(0,1).toUpperCase()}</Text></View><View style={{flex:1}}><Text style={styles.rowTitle}>{listing.title}</Text><Text style={styles.rowMeta}>{listing.category} · {listing.provider}</Text></View><Text style={styles.exploreStatus}>Published</Text></Pressable>
                  <Text style={styles.exploreDescription}>{listing.description}</Text>
                  <View style={styles.exploreMeta}><Text style={styles.rowMeta}>{listing.like_count} likes · {listing.comment_count} comments</Text><Text style={styles.rowMeta}>{new Date(listing.updated_at).toLocaleDateString()}</Text></View>
                  <View style={styles.exploreActions}><Pressable onPress={() => openExploreAgent(listing)}><Text style={styles.exploreActionText}>View details</Text></Pressable><Pressable onPress={() => toggleExploreAction(`/api/v1/explore/agents/${listing.id}/like`)}><Text style={styles.exploreActionText}>{listing.is_liked ? "♥ Liked" : "♡ Like"}</Text></Pressable><Pressable onPress={() => toggleExploreAction(`/api/v1/explore/agents/${listing.id}/follow`)}><Text style={styles.exploreActionText}>{listing.is_following ? "Following" : "Follow"}</Text></Pressable><Pressable onPress={() => startExploreConversation(listing)}><Text style={styles.exploreActionText}>Start session</Text></Pressable>{listing.is_owner ? <Pressable onPress={() => unpublishExploreAgent(listing)}><Text style={styles.exploreActionText}>Unpublish</Text></Pressable> : null}{listing.is_owner ? <Pressable onPress={() => {if(moderationOpenListing===listing.id){setModerationOpenListing(null);}else{loadModerationReports(listing.id);}}}><Text style={styles.exploreActionText}>Moderate reports</Text></Pressable> : null}<Pressable onPress={() => {setReportTarget({listingId:listing.id});setReportReason("");}}><Text style={styles.exploreActionText}>Report</Text></Pressable></View>
                  {moderationOpenListing===listing.id ? <View style={styles.exploreModerationMobile}><Text style={styles.fieldLabel}>PUBLISHER MODERATION</Text>{(moderationReports[listing.id] ?? []).map(report => <View key={report.id} style={styles.exploreModerationItemMobile}><Text style={styles.rowMeta}>{report.status} · {new Date(report.created_at).toLocaleString()}</Text><Text style={styles.exploreCommentBody}>{report.reason}</Text>{report.status==="pending" ? <View style={styles.exploreActions}><Pressable onPress={() => resolveModerationReport(listing.id,report.id,"dismiss")}><Text style={styles.exploreActionText}>Dismiss</Text></Pressable>{report.comment_id ? <Pressable onPress={() => resolveModerationReport(listing.id,report.id,"hide_comment")}><Text style={styles.exploreActionText}>Hide comment</Text></Pressable> : null}</View> : null}</View>)}{(moderationReports[listing.id] ?? []).length===0 ? <Text style={styles.muted}>No reports for this listing.</Text> : null}</View> : null}<View style={styles.exploreDiscussionMobile}><Text style={styles.fieldLabel}>COMMUNITY DISCUSSION</Text>{reportTarget?.listingId===listing.id ? <View style={styles.exploreReportForm}><TextInput value={reportReason} onChangeText={setReportReason} placeholder="Why are you reporting this content?" style={[styles.input,styles.multiline]} multiline/><ActionButton label="Submit report" onPress={submitExploreReport} disabled={!reportReason.trim() || busy} secondary/><Pressable onPress={() => setReportTarget(null)}><Text style={styles.exploreActionText}>Cancel report</Text></Pressable></View> : null}
                    {roots.map(comment => <View key={comment.id} style={styles.exploreCommentMobile}><View style={styles.exploreCommentAvatar}><Text style={styles.exploreAvatarText}>A</Text></View><View style={{flex:1}}><Text style={styles.exploreCommentAuthor}>{comment.author_label} · {new Date(comment.created_at).toLocaleString()}</Text>{editingCommentId===comment.id ? <><TextInput value={editingCommentDraft} onChangeText={setEditingCommentDraft} style={[styles.input,styles.multiline]} multiline/><View style={styles.exploreActions}><Pressable onPress={() => saveExploreComment(comment.id)}><Text style={styles.exploreActionText}>Save</Text></Pressable><Pressable onPress={() => setEditingCommentId(null)}><Text style={styles.exploreActionText}>Cancel</Text></Pressable></View></> : <Text style={styles.exploreCommentBody}>{comment.body}</Text>}<View style={styles.exploreActions}><Pressable onPress={() => toggleExploreAction(`/api/v1/explore/comments/${comment.id}/like`)}><Text style={styles.exploreActionText}>{comment.is_liked ? "♥" : "♡"} {comment.like_count}</Text></Pressable><Pressable onPress={() => setReplyTarget(replyTarget?.parentId===comment.id ? null : {listingId:listing.id,parentId:comment.id})}><Text style={styles.exploreActionText}>Reply · {comment.reply_count}</Text></Pressable><Pressable onPress={() => {setReportTarget({listingId:listing.id,commentId:comment.id});setReportReason("");}}><Text style={styles.exploreActionText}>Report</Text></Pressable>{comment.is_mine ? <><Pressable onPress={() => {setEditingCommentId(comment.id);setEditingCommentDraft(comment.body);}}><Text style={styles.exploreActionText}>Edit</Text></Pressable><Pressable onPress={() => deleteExploreComment(comment.id)}><Text style={styles.exploreActionText}>Delete</Text></Pressable></> : null}</View>
                      {comments.filter(reply => reply.parent_comment_id===comment.id).map(reply => <View key={reply.id} style={styles.exploreReplyMobile}><Text style={styles.exploreCommentAuthor}>{reply.author_label} · {new Date(reply.created_at).toLocaleString()}</Text>{editingCommentId===reply.id ? <><TextInput value={editingCommentDraft} onChangeText={setEditingCommentDraft} style={[styles.input,styles.multiline]} multiline/><View style={styles.exploreActions}><Pressable onPress={() => saveExploreComment(reply.id)}><Text style={styles.exploreActionText}>Save</Text></Pressable><Pressable onPress={() => setEditingCommentId(null)}><Text style={styles.exploreActionText}>Cancel</Text></Pressable></View></> : <Text style={styles.exploreCommentBody}>{reply.body}</Text>}<View style={styles.exploreActions}><Pressable onPress={() => toggleExploreAction(`/api/v1/explore/comments/${reply.id}/like`)}><Text style={styles.exploreActionText}>{reply.is_liked ? "♥" : "♡"} {reply.like_count}</Text></Pressable>{reply.is_mine ? <><Pressable onPress={() => {setEditingCommentId(reply.id);setEditingCommentDraft(reply.body);}}><Text style={styles.exploreActionText}>Edit</Text></Pressable><Pressable onPress={() => deleteExploreComment(reply.id)}><Text style={styles.exploreActionText}>Delete</Text></Pressable></> : null}</View></View>)}
                      {replyTarget?.listingId===listing.id && replyTarget.parentId===comment.id ? <View style={styles.exploreCommentInputRow}><TextInput value={exploreDrafts[listing.id] ?? ""} onChangeText={value => setExploreDrafts(current => ({...current,[listing.id]:value}))} placeholder="Write a reply…" style={[styles.input,styles.exploreCommentInput]}/><ActionButton label="Reply" onPress={() => submitExploreComment(listing.id,comment.id)} disabled={! (exploreDrafts[listing.id] ?? "").trim() || busy}/></View> : null}
                    </View></View>)}
                    {roots.length===0 ? <Text style={styles.muted}>No comments yet. Start the discussion.</Text> : null}
                    {comments.length >= 50 ? <Pressable onPress={() => loadMoreExploreComments(listing.id)}><Text style={styles.exploreActionText}>Load more comments</Text></Pressable> : null}<View style={styles.exploreCommentInputRow}><TextInput value={replyTarget?.listingId===listing.id ? "" : exploreDrafts[listing.id] ?? ""} onChangeText={value => setExploreDrafts(current => ({...current,[listing.id]:value}))} placeholder="Write a comment…" style={[styles.input,styles.exploreCommentInput]}/><ActionButton label="Post" onPress={() => submitExploreComment(listing.id)} disabled={!(exploreDrafts[listing.id] ?? "").trim() || busy}/></View>
                  </View>
                </View>;
              })}
              {exploreAgents.length===0 ? <View style={styles.panel}><Text style={styles.rowTitle}>No public agents yet</Text><Text style={styles.muted}>Publish an agent from Profile to make it discoverable.</Text></View> : null}
            </ExploreScreen>
          ) : mobileChatOpen && chatDetail ? (
            <>
              <View style={styles.chatTopBar}>
                <Pressable accessibilityRole="button" accessibilityLabel="Back to chats" onPress={() => setMobileChatOpen(false)} style={styles.chatBackButton}><Text style={styles.chatBackText}>‹</Text></Pressable>
                <View style={{ flex: 1, minWidth: 0 }}>
                  <Text numberOfLines={1} style={styles.chatTopTitle}>{chatDetail.chat.title}</Text>
                  <Text style={styles.chatTopSubtitle}>Future</Text>
                </View>
              </View>
              <View style={styles.chatTranscript}>
                {(chatSending || activeSupervisorRun) ? (
                  <View accessibilityRole="progressbar" accessibilityLabel={progressLabel || "Future is working"} style={{ flexDirection: "row", alignItems: "center", gap: 10, alignSelf: "flex-start", maxWidth: "100%", paddingVertical: 11, paddingHorizontal: 13, borderRadius: 14, backgroundColor: futureTheme.color.surfaceRaised }}>
                    <ActivityIndicator size="small" color={futureTheme.color.primary} />
                    <View style={{ flex: 1 }}>
                      <Text style={{ color: futureTheme.color.text, fontSize: 12, fontWeight: "700" }}>{progressLabel || "Future is working"}</Text>
                      <Text style={{ color: futureTheme.color.textMuted, fontSize: 11, marginTop: 2 }}>{activeSupervisorRun?.title ?? "Future is processing your message and coordinating the next step."}</Text>
                    </View>
                    {(chatDetail.chat.involved_agents ?? []).slice(0, 3).map(identity => <AgentAvatar key={identity} identity={identity} size={26} />)}
                  </View>
                ) : null}
                {chatMessages.map(message => {
                  const respondingAgent = message.role === "assistant" && message.answered_by
                    ? agents.find(agent => agent.id === message.answered_by)
                    : undefined;
                  const assistantMessage = message.role !== "user";
                  const author = message.author ?? null;
                  const supervisor = /supervisor|planner|orchestrator/i.test(author?.role ?? "");
                  const rightAligned = message.role === "user" || supervisor;
                  const agentLabel = author?.display_name ?? respondingAgent?.display_name ?? "Future";
                  const avatarUri = author?.avatar_url ?? respondingAgent?.avatar_url ?? null;
                  const avatarIdentity = author?.agent_id ?? respondingAgent?.id ?? message.answered_by ?? agentLabel;
                  const avatarSource = avatarUri ? { uri: avatarUri } : null;
                  return (
                    <View key={message.id} style={[styles.chatMessageRow, rightAligned && styles.chatUserRow]}>
                      {!rightAligned ? (avatarSource
                        ? <Image source={avatarSource} style={styles.agentMessageAvatar} resizeMode="cover" />
                        : <AgentAvatar identity={avatarIdentity} size={34} />) : null}
                      <View style={[styles.messageBubbleMobile, rightAligned && styles.userMessageBubble, !rightAligned && styles.agentMessageBubble, supervisor && { backgroundColor: futureTheme.color.surfaceRaised }]}>
                        <Text style={styles.messageSenderMobile}>{message.role === "user" ? "You" : author ? `${agentLabel} · ${author.role}` : agentLabel}</Text>
                        <Text selectable style={[styles.messageTextMobile, { minHeight: 110 }]} numberOfLines={expandedMessages[message.id] ? undefined : 5}>{message.content}</Text>
                        <View style={{ flexDirection: "row", justifyContent: "flex-end", alignItems: "center", gap: 14 }}>
                          {message.content.split("\n").length > 5 || message.content.length > 420 ? <Pressable onPress={() => setExpandedMessages(current => ({ ...current, [message.id]: !current[message.id] }))}><Text style={{ color: futureTheme.color.link, fontSize: 10, fontWeight: "700" }}>{expandedMessages[message.id] ? "Show less" : "Expand"}</Text></Pressable> : null}
                          <Text style={styles.messageTime}>{new Date(message.created_at).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" })}</Text>
                        </View>
                      </View>
                    </View>
                  );
                })}
                {liveDeltas.map(item => {
                  const identity = agents.find(agent => agent.id === item.agent_id);
                  const right = /planner|checker|arbiter|supervisor/.test(item.stage);
                  return (
                    <View key={item.id} style={[styles.chatMessageRow, right && styles.chatUserRow]}>
                      {!right ? (identity?.avatar_url
                        ? <Image source={{ uri: identity.avatar_url }} style={styles.agentMessageAvatar} resizeMode="cover" />
                        : <AgentAvatar identity={item.agent_id} size={30} />) : null}
                      <View style={[styles.messageBubbleMobile, right ? styles.userMessageBubble : styles.agentMessageBubble]}>
                        <Text style={styles.messageSenderMobile}>{identity?.display_name ?? "Agent"} · {item.stage.replaceAll("_", " ")} · Live</Text>
                        <Text selectable style={[styles.messageTextMobile, { minHeight: 110 }]}>{item.content}</Text>
                      </View>
                      {right ? (identity?.avatar_url
                        ? <Image source={{ uri: identity.avatar_url }} style={styles.agentMessageAvatar} resizeMode="cover" />
                        : <AgentAvatar identity={item.agent_id} size={30} />) : null}
                    </View>
                  );
                })}
                {chatMessages.length === 0 ? <Text style={styles.muted}>Start a conversation with Future.</Text> : null}
              </View>
              <View style={styles.chatComposerDock}>
                <TextInput value={messageDraft} onChangeText={setMessageDraft} placeholder="Message Future…" style={[styles.input, styles.multiline]} multiline />
                <ActionButton label={busy ? "Sending…" : "Send"} onPress={sendChatMessage} disabled={!messageDraft.trim() || chatSending} />
              </View>
            </>
          ) : (
            <SessionPanel>
              <View style={styles.chatListHeading}><Text style={styles.screenTitle}>Chats</Text><Text style={styles.chatListCaption}>Your conversations</Text></View>
              <View style={styles.newChatRow}><TextInput value={chatTitle} onChangeText={setChatTitle} placeholder="New conversation" style={[styles.input,styles.newChatInput]} maxLength={160}/><ActionButton label="＋" onPress={createChat} disabled={!chatTitle.trim() || busy}/></View>
              {chats.map(chat => (
                <SessionCard
                  key={chat.id}
                  session={chat}
                  styles={styles}
                  onOpen={() => { setActiveChat(chat.id); setMobileChatOpen(true); }}
                />
              ))}
              {chats.length === 0 ? <View style={styles.panel}><Text style={styles.rowTitle}>No chats yet</Text><Text style={styles.muted}>Your conversations will appear here.</Text></View> : null}
            </SessionPanel>
            )}
            </>
          )}
        </ScrollView>

        {menuOpen ? <View style={styles.mobileMenu} accessibilityLabel="Session workspace menu">
          <Pressable style={styles.mobileMenuItem} onPress={() => { setActiveTab("chats"); setMobileChatOpen(false); setMenuOpen(false); }}><Text style={styles.mobileMenuItemText}>Chats</Text></Pressable>
          <Pressable style={styles.mobileMenuItem} onPress={() => { setActiveTab("explore"); setMobileChatOpen(false); setMenuOpen(false); }}><Text style={styles.mobileMenuItemText}>Explore agents</Text></Pressable>
          <Pressable style={styles.mobileMenuItem} onPress={() => { setAvailableAgentsOpen(true); setMenuOpen(false); }}><Text style={styles.mobileMenuItemText}>Add agents</Text></Pressable>
          <Pressable style={styles.mobileMenuItem} onPress={() => { setProfileOpen(true); setMenuOpen(false); }}><Text style={styles.mobileMenuItemText}>Profile & workspace settings</Text></Pressable>
          <Pressable style={styles.mobileMenuItem} onPress={() => { setSelected(null); setActiveTab("chats"); setMenuOpen(false); }}><Text style={styles.mobileMenuItemText}>All workspaces</Text></Pressable>
          <Pressable style={styles.mobileMenuItem} onPress={() => { setMenuOpen(false); onSignOut(); }}><Text style={[styles.mobileMenuItemText, { color: futureTheme.color.errorText }]}>Sign out</Text></Pressable>
        </View> : null}
        {selected ? <HomeScreen activeTab={activeTab} unreadCount={chats.reduce((total, chat) => total + chat.unread_count, 0)} onTabChange={tab => { setActiveTab(tab); setMobileChatOpen(false); }} /> : null}

        {selected && !profileOpen ? (
          <>
            {quickChatOpen ? <View style={styles.quickChatComposer}>
              <Text style={styles.fieldLabel}>NEW SESSION</Text>
              <TextInput autoFocus value={chatTitle} onChangeText={setChatTitle} onSubmitEditing={createChat} returnKeyType="done" placeholder="What are we working on?" style={styles.input} maxLength={160} />
              <View style={{ flexDirection: "row", gap: 8 }}>
                <View style={{ flex: 1 }}><ActionButton label="Create session" onPress={createChat} disabled={!chatTitle.trim() || busy} /></View>
                <ActionButton label="Cancel" onPress={() => { setQuickChatOpen(false); setChatTitle(""); }} secondary />
              </View>
            </View> : null}
            <Pressable accessibilityRole="button" accessibilityLabel="Create a new session" onPress={() => { setActiveTab("chats"); setMobileChatOpen(false); setQuickChatOpen(value => !value); }} style={styles.homeFab}>
              <Text style={styles.homeFabText}>{quickChatOpen ? "×" : "+"}</Text>
            </Pressable>
          </>
        ) : null}
        <ProfileModal visible={availableAgentsOpen} onClose={() => setAvailableAgentsOpen(false)}>
          <View style={styles.screenHeading}>
            <Pressable onPress={() => setAvailableAgentsOpen(false)}><Text style={styles.back}>← Back</Text></Pressable>
            <Text style={styles.screenTitle}>Available agents</Text>
            <Text style={styles.description}>Agents already qualified and available in this workspace. Adding or assigning agents is disabled for now.</Text>
          </View>
          <View style={styles.panel}>
            {agents.length ? agents.map(agent => (
              <View key={agent.id} style={{ flexDirection: "row", alignItems: "center", gap: 12, paddingVertical: 11 }}>
                <View style={styles.profileAvatarFallback}><Text style={styles.profileAvatarFallbackText}>{agent.display_name.slice(0, 1).toUpperCase()}</Text></View>
                <View style={{ flex: 1 }}>
                  <Text style={styles.rowTitle}>{agent.display_name}</Text>
                  <Text style={styles.rowMeta}>{agent.provider}</Text>
                </View>
                <Text style={[styles.rowMeta, { opacity: 0.55 }]}>Unavailable</Text>
              </View>
            )) : <Text style={styles.muted}>No workspace agents are currently registered. The global approved model catalogue is not exposed to this screen yet.</Text>}
          </View>
        </ProfileModal>
        <ProfileModal visible={profileOpen} onClose={() => setProfileOpen(false)}>
          {profileContent}
        </ProfileModal>


        {notificationsOpen && <NotificationsModal notifications={notifications} style={styles.notificationsOverlay} onMarkAllRead={markAllNotificationsRead} onClose={() => setNotificationsOpen(false)} onOpenNotification={openNotification} styles={styles} /> }
        {error ? <View style={styles.mobileError}><Text style={styles.errorText}>{error}</Text></View> : null}
      </View>
    </WorkspaceView>
  );
}

function createStyles(futureTheme: FutureTheme) { return StyleSheet.create({
  authPage: { flexGrow: 1, justifyContent: "center", paddingHorizontal: 26, paddingVertical: 42, backgroundColor: futureTheme.color.canvas },
  authBrand: { flexDirection: "row", alignItems: "center", gap: 11, marginBottom: 42 },
  authEyebrow: { color: futureTheme.color.link, fontSize: 10, fontWeight: "800", letterSpacing: 2, marginBottom: 12 },
  authTitle: { color: futureTheme.color.text, fontSize: 30, lineHeight: 36, fontWeight: "700", letterSpacing: -0.8, marginBottom: 10 },
  authLabel: { color: futureTheme.color.textMuted, fontSize: 10, fontWeight: "700", letterSpacing: 1.1, marginTop: 18, marginBottom: 8 },
  authInput: { height: 52, borderRadius: 13, borderWidth: 1, borderColor: futureTheme.color.border, backgroundColor: futureTheme.color.surface, color: futureTheme.color.text, paddingHorizontal: 15, fontSize: 14 },
  authPasswordWrap: { minHeight: 52, flexDirection: "row", alignItems: "center", borderRadius: 13, borderWidth: 1, borderColor: futureTheme.color.border, backgroundColor: futureTheme.color.surface },
  authPasswordInput: { flex: 1, height: 52, color: futureTheme.color.text, paddingHorizontal: 15, fontSize: 14 },
  authShowPassword: { color: futureTheme.color.link, fontSize: 12, fontWeight: "700", paddingHorizontal: 15, paddingVertical: 16 },
  authForgot: { color: futureTheme.color.link, fontSize: 12, fontWeight: "700", textAlign: "right", marginTop: 17 },
  authDivider: { flexDirection: "row", alignItems: "center", gap: 10, marginTop: 28, marginBottom: 15 },
  authDividerLine: { flex: 1, height: 1, backgroundColor: futureTheme.color.border },
  authDividerText: { color: futureTheme.color.textSubtle, fontSize: 9, fontWeight: "800", letterSpacing: 1 },
  authLink: { color: futureTheme.color.link, fontSize: 13, fontWeight: "700", textAlign: "center", paddingVertical: 12 },
  authFootnote: { color: futureTheme.color.textSubtle, fontSize: 10, textAlign: "center", marginTop: 22 },
  authNotice: { color: futureTheme.color.link, backgroundColor: futureTheme.color.selected, borderRadius: 10, padding: 12, fontSize: 12, lineHeight: 18, marginTop: 12 },

  safe: { flex: 1, backgroundColor: futureTheme.color.canvas },
  page: { padding: 22, paddingTop: 26, paddingBottom: 48 },
  brandRow: { flexDirection: "row", alignItems: "center", marginBottom: 42 },
  logo: { width: 38, height: 38, borderRadius: 13, alignItems: "center", justifyContent: "center" },
  logoText: { color: futureTheme.color.accentText, fontSize: 21, fontWeight: "800" },
  brand: { marginLeft: 11, color: futureTheme.color.text, fontSize: 12, fontWeight: "800", letterSpacing: 2 },
  version: { marginLeft: "auto", backgroundColor: futureTheme.color.surfaceRaised, borderRadius: 20, paddingHorizontal: 10, paddingVertical: 5 },
  versionText: { color: futureTheme.color.accent, fontSize: 10, fontWeight: "700" },
  eyebrow: { color: futureTheme.color.accent, fontSize: 10, letterSpacing: 1.5, fontWeight: "700" },
  title: { color: futureTheme.color.text, fontSize: 34, fontWeight: "800", letterSpacing: -1.2, marginTop: 12 },
  description: { color: futureTheme.color.textMuted, fontSize: 14, lineHeight: 22, marginTop: 12, marginBottom: 22 },
  panel: { backgroundColor: futureTheme.color.surface, borderRadius: 17, padding: 17, marginTop: 14, borderWidth: 1, borderColor: futureTheme.color.border },
  panelTitle: { color: futureTheme.color.text, fontSize: 13, fontWeight: "800", marginBottom: 13 },
  statusRow: { flexDirection: "row", alignItems: "center", gap: 9, marginBottom: 8 },
  dot: { width: 8, height: 8, borderRadius: 4, backgroundColor: futureTheme.color.warning },
  online: { backgroundColor: futureTheme.color.success },
  statusText: { color: futureTheme.color.text, fontSize: 12, fontWeight: "700", flex: 1 },
  input: { borderWidth: 1, borderColor: futureTheme.color.border, borderRadius: 10, paddingHorizontal: 12, paddingVertical: 11, color: futureTheme.color.text, fontSize: 12, marginBottom: 9, backgroundColor: futureTheme.color.surfaceInput },
  multiline: { minHeight: 86, textAlignVertical: "top" },
  button: { borderRadius: 10, backgroundColor: futureTheme.color.accent, paddingVertical: 12, paddingHorizontal: 14, alignItems: "center", marginVertical: 5 },
  buttonText: { color: futureTheme.color.accentText, fontSize: 11, fontWeight: "800" },
  secondaryButton: { backgroundColor: futureTheme.color.surfaceRaised },
  secondaryButtonText: { color: futureTheme.color.accent },
  disabled: { opacity: 0.45 },
  listRow: { borderTopWidth: 1, borderTopColor: futureTheme.color.border, paddingVertical: 11, marginTop: 7 },
  contextChoice: { paddingVertical: 7, paddingHorizontal: 9, borderRadius: 9, backgroundColor: futureTheme.color.surfaceRaised, marginBottom: 5 },
  responseNote: { color: futureTheme.color.accent, fontSize: 10, marginTop: 8 },
  rowTitle: { color: futureTheme.color.text, fontSize: 12, fontWeight: "700" },
  rowMeta: { color: futureTheme.color.textMuted, fontSize: 10, lineHeight: 15, marginTop: 4 },
  muted: { color: futureTheme.color.textSubtle, fontSize: 11, lineHeight: 17, marginTop: 10 },
  fieldLabel: { color: futureTheme.color.textMuted, fontSize: 9, fontWeight: "800", letterSpacing: 1, marginBottom: 8 },
  agentChoice: { borderWidth: 1, borderColor: futureTheme.color.border, borderRadius: 10, padding: 10, marginBottom: 7 },
  agentChoiceActive: { borderColor: futureTheme.color.accent, backgroundColor: futureTheme.color.surfaceRaised },
  workspaceRow: { flexDirection: "row", alignItems: "center", paddingVertical: 12, borderTopWidth: 1, borderTopColor: futureTheme.color.border, marginTop: 8 },
  workspaceGlyph: { width: 34, height: 34, borderRadius: 12, backgroundColor: futureTheme.color.surfaceRaised, alignItems: "center", justifyContent: "center" },
  glyphText: { color: futureTheme.color.accent, fontSize: 13, fontWeight: "800" },
  workspaceCopy: { flex: 1, marginLeft: 11 },
  chevron: { color: futureTheme.color.textSubtle, fontSize: 24 },
  back: { color: futureTheme.color.accent, fontSize: 12, marginBottom: 20 },
  error: { backgroundColor: futureTheme.color.surfaceRaised, borderRadius: 10, padding: 12, marginTop: 14 },
  errorText: { color: futureTheme.color.errorText, fontSize: 11 },
  footer: { color: futureTheme.color.textSubtle, fontSize: 9, letterSpacing: 1.1, marginTop: 34, textAlign: "center" },
  warning: { color: futureTheme.color.warningText, fontSize: 10, lineHeight: 15, marginTop: 10, textAlign: "center" },

  mobileRoot: { flex:  1, backgroundColor: futureTheme.color.canvas },
  mobileHeader: { minHeight: 64, paddingHorizontal: 16, flexDirection: "row", alignItems: "center", gap: 11, backgroundColor: futureTheme.color.canvas },
  mobileMenuButton: { width: 34, height: 38, borderRadius: 19, alignItems: "center", justifyContent: "center", backgroundColor: futureTheme.color.surface },
  mobileMenuIcon: { color: futureTheme.color.link, fontSize: 19, fontWeight: "700" },
  mobileMenu: { position: "absolute", zIndex: 42, top: 60, left: 12, width: 224, padding: 7, borderRadius: 15, backgroundColor: futureTheme.color.surfaceRaised, elevation: 20, shadowColor: futureTheme.effects.shadow, shadowOpacity: 0.3, shadowRadius: 14, shadowOffset: { width: 0, height: 6 } },
  mobileMenuItem: { minHeight: 43, justifyContent: "center", paddingHorizontal: 13, borderRadius: 10 },
  mobileMenuItemText: { color: futureTheme.color.text, fontSize: 12, fontWeight: "700" },
  mobileBrandMark: { width: 38, height: 38, borderRadius: 19, backgroundColor: futureTheme.color.primary, alignItems: "center", justifyContent: "center" },
  mobileBrandMarkText: { color: futureTheme.color.text, fontSize: 18, fontWeight: "900" },
  mobileHeaderCopy: { flex: 1, gap: 2 },
  mobileBrand: { color: futureTheme.color.text, fontSize: 11, fontWeight: "900", letterSpacing: 2 },
  mobileWorkspace: { color: futureTheme.color.textMuted, fontSize: 10 },
  mobileProfileButton: { width: 38, height: 38, borderRadius: 19, backgroundColor: futureTheme.color.primary, alignItems: "center", justifyContent: "center", overflow: "hidden" },
  mobileNotificationButton: { width: 36, height: 36, borderRadius: 18, backgroundColor: futureTheme.color.surfaceRaised, alignItems: "center", justifyContent: "center" },
  mobileNotificationIcon: { color: futureTheme.color.link, fontSize: 17 },
  mobileNotificationBadge: { position: "absolute", top: -4, right: -4, minWidth: 17, height: 17, borderRadius: 9, paddingHorizontal: 4, backgroundColor: futureTheme.color.primary, color: futureTheme.color.text, fontSize: 8, fontWeight: "900", textAlign: "center", textAlignVertical: "center" },
  mobileProfileImage: { width: 38, height: 38, borderRadius: 19 },
  mobileProfileInitial: { color: futureTheme.color.text, fontSize: 14, fontWeight: "800" },
  mobileContent: { paddingHorizontal: 13, paddingTop: 10, paddingBottom: 160 },
  screenHeading: { marginBottom: 15, gap: 6 },
  screenTitle: { color: futureTheme.color.text, fontSize: 25, fontWeight: "800", letterSpacing: -0.6 },
  profileIdentityMobile: { flexDirection: "row", alignItems: "center", gap: 12, marginBottom: 18 },
  profileMetricsMobile: { gap: 8, paddingVertical: 14, marginBottom: 14, borderTopWidth: 1, borderTopColor: futureTheme.color.border, borderBottomWidth: 1, borderBottomColor: futureTheme.color.border },
  profileAvatarMobile: { width: 48, height: 48, borderRadius: 24 },
  profileAvatarFallback: { width: 48, height: 48, borderRadius: 24, backgroundColor: futureTheme.color.primary, alignItems: "center", justifyContent: "center" },
  profileAvatarFallbackText: { color: futureTheme.color.primaryText, fontSize: 18, fontWeight: "800" },
  mobileStatsGrid: { flexDirection: "row", flexWrap: "wrap", gap: 8, marginBottom: 20 },
  mobileStat: { width: "31%", minHeight: 65, borderRadius: 12, padding: 10, backgroundColor: futureTheme.color.surfaceRaised, justifyContent: "center", gap: 3 },
  mobileStatValue: { color: futureTheme.color.text, fontSize: 19, fontWeight: "800" },
  mobileStatLabel: { color: futureTheme.color.textMuted, fontSize: 9 },
  chatCardMobile: { width: "100%", padding: 16, borderRadius: 17, backgroundColor: futureTheme.color.surface, marginBottom: 12, gap: 13 },
  chatCardMobileHeader: { flexDirection: "row", alignItems: "center", gap: 11 },
  chatCardMobileAvatar: { width: 46, height: 46, borderRadius: 23, backgroundColor: futureTheme.color.primary, alignItems: "center", justifyContent: "center" },
  chatCardMobileAvatarText: { color: futureTheme.color.primaryText, fontSize: 15, fontWeight: "800" },
  chatCardMobileTitle: { color: futureTheme.color.text, fontSize: 13, fontWeight: "800" },
  chatCardMobileAgent: { color: futureTheme.color.textMuted, fontSize: 10, marginTop: 4 },
  chatCardMobileTime: { color: futureTheme.color.textSubtle, fontSize: 9, maxWidth: 86, textAlign: "right" },
  chatCardMobilePreview: { color: futureTheme.color.text, fontSize: 12, lineHeight: 19 },
  chatCardMobileProgress: { width: "100%", height: 4, overflow: "hidden", borderRadius: 999, backgroundColor: futureTheme.color.borderStrong },
  chatCardMobileProgressFill: { height: 4, borderRadius: 999, backgroundColor: futureTheme.color.primary },
  chatCardMobileFooter: { flexDirection: "row", justifyContent: "space-between", alignItems: "center", gap: 8 },
  chatCardMobileActions: { flexDirection: "row", alignItems: "center", gap: 13 },
  chatUnreadCount: { minWidth: 19, height: 19, overflow: "hidden", borderRadius: 10, textAlign: "center", textAlignVertical: "center", paddingHorizontal: 5, backgroundColor: futureTheme.color.primary, color: futureTheme.color.primaryText, fontSize: 9, fontWeight: "900" },
  chatCardMobileLike: { color: futureTheme.color.link, fontSize: 16, fontWeight: "800" },
  chatCardMobileArchive: { color: futureTheme.color.textMuted, fontSize: 9, fontWeight: "700" },
  chatCardMobileMeta: { color: futureTheme.color.textMuted, fontSize: 9, flex: 1 },
  chatCardMobileOpen: { color: futureTheme.color.link, fontSize: 9, fontWeight: "800" },
  homeFab: { position: "absolute", right: 22, bottom: 88, width: 58, height: 58, borderRadius: 29, backgroundColor: futureTheme.color.primary, alignItems: "center", justifyContent: "center", elevation: 16, shadowColor: futureTheme.effects.shadow, shadowOpacity: 0.28, shadowRadius: 10, shadowOffset: { width: 0, height: 5 } },
  homeFabText: { color: futureTheme.color.primaryText, fontSize: 32, fontWeight: "400", lineHeight: 36 },
  quickChatComposer: { position: "absolute", zIndex: 30, left: 14, right: 14, bottom: 162, padding: 15, borderRadius: 18, backgroundColor: futureTheme.color.surfaceRaised, gap: 10, elevation: 18 },

  mobileNavItem: { flex: 1, borderRadius: 22, paddingVertical: 9, flexDirection: "row", justifyContent: "center", alignItems: "center", gap: 7 },
  mobileNavItemActive: { backgroundColor: futureTheme.color.selected },
  mobileNavIcon: { color: futureTheme.color.textMuted, fontSize: 17 },
  mobileNavText: { color: futureTheme.color.textMuted, fontSize: 11, fontWeight: "700" },
  mobileNavBadge: { minWidth: 18, height: 18, borderRadius: 9, paddingHorizontal: 5, backgroundColor: futureTheme.color.primary, color: futureTheme.color.primaryText, fontSize: 9, fontWeight: "900", textAlign: "center", textAlignVertical: "center" },
  mobileError: { marginHorizontal: 14, marginBottom: 72, padding: 10, borderRadius: 10, backgroundColor: futureTheme.color.surfaceRaised },
  notificationsOverlay: { position: "absolute", zIndex: 45, top: 64, left: 10, right: 10, bottom: 78, padding: 14, borderRadius: 18, backgroundColor: futureTheme.color.surface, elevation: 16 },
  notificationsHeader: { flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 8, paddingBottom: 12 },
  notificationsHeaderActions: { flexDirection: "row", alignItems: "center", gap: 12 },
  notificationsList: { gap: 8, paddingBottom: 20 },
  notificationItemMobile: { padding: 12, borderRadius: 12, backgroundColor: futureTheme.color.surfaceRaised, gap: 5 },
  notificationReadMobile: { opacity: 0.65 },
  notificationTime: { color: futureTheme.color.textSubtle, fontSize: 9 },
  exploreCardMobile: { width: "100%", padding: 16, borderRadius: 17, backgroundColor: futureTheme.color.surface, marginBottom: 12, gap: 12 },
  exploreCardHeader: { flexDirection: "row", alignItems: "center", gap: 11 },
  exploreAvatar: { width: 46, height: 46, borderRadius: 23, backgroundColor: futureTheme.color.primary, alignItems: "center", justifyContent: "center" },
  exploreAvatarText: { color: futureTheme.color.primaryText, fontSize: 15, fontWeight: "800" },
  exploreStatus: { color: futureTheme.color.link, fontSize: 9, fontWeight: "700" },
  exploreDescription: { color: futureTheme.color.text, fontSize: 12, lineHeight: 19 },
  exploreMeta: { flexDirection: "row", justifyContent: "space-between", gap: 8 },
  chatListHeading: { marginBottom: 18, gap: 3 },
  chatListCaption: { color: futureTheme.color.textMuted, fontSize: 11 },
  chatScreenContent: { flexGrow: 1, paddingHorizontal: 0, paddingTop: 0, paddingBottom: 112 },
  chatTopBar: { minHeight: 62, paddingHorizontal: 15, flexDirection: "row", alignItems: "center", gap: 12, borderBottomWidth: 1, borderBottomColor: futureTheme.color.border },
  chatBackButton: { width: 34, height: 38, justifyContent: "center" },
  chatBackText: { color: futureTheme.color.text, fontSize: 32, lineHeight: 36 },
  chatTopTitle: { color: futureTheme.color.text, fontSize: 14, fontWeight: "700" },
  chatTopSubtitle: { color: futureTheme.color.textMuted, fontSize: 10, marginTop: 2 },
  chatTranscript: { paddingHorizontal: 15, paddingTop: 18, paddingBottom: 24, gap: 20 },
  chatMessageRow: { flexDirection: "row", alignItems: "flex-start", gap: 10, width: "100%" },
  chatUserRow: { justifyContent: "flex-end" },
  agentMessageAvatar: { width: 30, height: 30, borderRadius: 15, marginTop: 2, backgroundColor: futureTheme.color.surfaceRaised },
  agentMessageAvatarFallback: { width: 30, height: 30, borderRadius: 15, marginTop: 2, backgroundColor: futureTheme.color.primary, alignItems: "center", justifyContent: "center" },
  agentMessageAvatarText: { color: futureTheme.color.primaryText, fontSize: 12, fontWeight: "800" },
  messageBubbleMobile: { maxWidth: "88%", paddingVertical: 11, paddingHorizontal: 13, borderRadius: 17, backgroundColor: futureTheme.color.surfaceRaised, marginBottom: 0, gap: 6, flexShrink: 1 },
  agentMessageBubble: { flex: 1 },
  userMessageBubble: { maxWidth: "88%", padding: 12, borderRadius: 18, borderBottomRightRadius: 5, backgroundColor: futureTheme.color.primary + "22" },
  messageSenderMobile: { color: futureTheme.color.link, fontSize: 11, fontWeight: "700" },
  messageTextMobile: { color: futureTheme.color.text, fontSize: 14, lineHeight: 22 },
  messageTime: { color: futureTheme.color.textSubtle, fontSize: 9, marginTop: 2 },
  memoryTypeRow: { flexDirection: "row", flexWrap: "wrap", gap: 7, marginBottom: 8 },
  memoryTypeChip: { paddingHorizontal: 9, paddingVertical: 7, borderRadius: 18, backgroundColor: futureTheme.color.surfaceRaised },
  newChatRow: { flexDirection: "row", alignItems: "center", gap: 8, marginBottom: 13 },
  newChatInput: { flex: 1, marginBottom: 0 },
  chatComposerDock: { paddingHorizontal: 14, paddingTop: 10, paddingBottom: 16, borderTopWidth: 1, borderTopColor: futureTheme.color.border, backgroundColor: futureTheme.color.canvas },

  exploreSortRow: { flexDirection: "row", flexWrap: "wrap", gap: 7, marginBottom: 12 },
  exploreSortChip: { paddingHorizontal: 12, paddingVertical: 8, borderRadius: 18, backgroundColor: futureTheme.color.surfaceRaised },
  exploreActions: { flexDirection: "row", flexWrap: "wrap", alignItems: "center", gap: 15, marginTop: 9 },
  exploreActionText: { color: futureTheme.color.link, fontSize: 10, fontWeight: "700" },
  exploreDiscussionMobile: { borderTopWidth: 1, borderTopColor: futureTheme.color.border, paddingTop: 12, marginTop: 4, gap: 12 },
  exploreModerationMobile: { padding: 11, borderRadius: 12, backgroundColor: futureTheme.color.surfaceRaised, gap: 9 },
  exploreModerationItemMobile: { gap: 5, paddingVertical: 8, borderTopWidth: 1, borderTopColor: futureTheme.color.border },
  exploreReportForm: { padding: 10, borderRadius: 12, backgroundColor: futureTheme.color.surfaceRaised, gap: 8 },
  exploreCommentMobile: { flexDirection: "row", alignItems: "flex-start", gap: 9 },
  exploreCommentAvatar: { width: 30, height: 30, borderRadius: 15, backgroundColor: futureTheme.color.primary, alignItems: "center", justifyContent: "center" },
  exploreCommentAuthor: { color: futureTheme.color.textMuted, fontSize: 9, fontWeight: "700" },
  exploreCommentBody: { color: futureTheme.color.text, fontSize: 11, lineHeight: 17, marginTop: 4 },
  exploreReplyMobile: { marginTop: 10, marginLeft: 10, paddingLeft: 10, borderLeftWidth: 2, borderLeftColor: futureTheme.color.selected },
  exploreCommentInputRow: { flexDirection: "row", alignItems: "center", gap: 7, marginTop: 8 },
  exploreCommentInput: { flex: 1, marginBottom: 0 },
}); }


function AuthGate() {
  const queryClient = useQueryClient();
  const previousUserId = useRef<string | null>(null);
  const { theme: futureTheme } = useFutureTheme();
  const styles = useMemo(() => createStyles(futureTheme), [futureTheme]);
  const [user, setUser] = useState<GoogleUser | null>(null);
  const [ready, setReady] = useState(false);
  const [authError, setAuthError] = useState("");
  const [working, setWorking] = useState(false);
  const googleClientIds = {
    web: process.env.EXPO_PUBLIC_GOOGLE_WEB_CLIENT_ID,
    android: process.env.EXPO_PUBLIC_GOOGLE_ANDROID_CLIENT_ID,
    ios: process.env.EXPO_PUBLIC_GOOGLE_IOS_CLIENT_ID
  };
  const activeGoogleClientId = Platform.select({
    android: googleClientIds.android,
    ios: googleClientIds.ios,
    default: googleClientIds.web
  });
  const googleAuthConfigured = Boolean(activeGoogleClientId);
  const [request, response, promptAsync] = useIdTokenAuthRequest({
    clientId: activeGoogleClientId || "not-configured.apps.googleusercontent.com",
    webClientId: googleClientIds.web,
    androidClientId: googleClientIds.android,
    iosClientId: googleClientIds.ios,
    selectAccount: true
  });

  useEffect(() => {
    const firebaseAuth = auth;
    if (!firebaseAuth) { setReady(true); return; }
    let active = true;
    handleAuthExpired = () => {
      void clearPrivateCache(queryClient, nativeQueryPersister);
      previousUserId.current = null;
      setUser(null);
      setAuthError("Your Future session expired. Sign in again.");
    };
    const unsubscribe = onAuthStateChanged(firebaseAuth, async current => {
      if (!active) return;
      if (!current) {
        if (previousUserId.current) await clearPrivateCache(queryClient, nativeQueryPersister);
        previousUserId.current = null;
        setUser(null);
        setReady(true);
        return;
      }
      if (previousUserId.current && previousUserId.current !== current.uid) {
        await clearPrivateCache(queryClient, nativeQueryPersister);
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
      handleAuthExpired = null;
    };
  }, []);

  useEffect(() => {
    if (response?.type !== "success") return;
    const googleToken = response.params.id_token;
    if (!googleToken) {
      setAuthError("Google did not return a valid identity token. Please try again.");
      return;
    }
    let active = true;
    setWorking(true);
    setAuthError("");
    void (async () => {
      try {
        if (!auth) throw new Error("Firebase is not configured.");
        const credential = GoogleAuthProvider.credential(googleToken);
        const result = await signInWithCredential(auth, credential);
        if (!active) return;
        setUser({
          uid: result.user.uid,
          displayName: result.user.displayName,
          email: result.user.email,
          photoURL: result.user.photoURL
        });
      } catch (cause) {
        if (active) setAuthError(cause instanceof Error ? cause.message : "Firebase sign-in failed.");
      } finally {
        if (active) setWorking(false);
      }
    })();
    return () => { active = false; };
  }, [response]);

  const signOutGoogle = async () => {
    await clearPrivateCache(queryClient, nativeQueryPersister);
    previousUserId.current = null;
    setUser(null);
    setAuthError("");
    const registration = await getCurrentDevicePushToken();
    if (registration && auth?.currentUser) {
      try {
        const idToken = await auth.currentUser.getIdToken();
        await fetch(`${API_BASE_URL}/api/v1/notifications/devices`, {
          method: "DELETE",
          headers: {
            "Content-Type": "application/json",
            Authorization: `Bearer ${idToken}`
          },
          body: JSON.stringify({ token: registration.token })
        });
      } catch {
        // Sign-out must remain available if device cleanup cannot reach the API.
      }
    }
    if (auth) await firebaseSignOut(auth);
  };

  if (!ready) return <SafeAreaView style={styles.safe}><View style={styles.authPage}><ActivityIndicator/><Text style={styles.muted}>Restoring your secure session…</Text></View></SafeAreaView>;
  if (!auth) return <SafeAreaView style={styles.safe}><View style={styles.authPage}><Text style={styles.authTitle}>Firebase configuration required</Text><Text style={styles.description}>Set the EXPO_PUBLIC_FIREBASE_* environment variables and restart Future.</Text></View></SafeAreaView>;
  if (user) return <WorkspaceApp user={user} onSignOut={signOutGoogle} onProfileUpdated={updates => setUser(current => current ? { ...current, ...updates } : current)}/>;
  if (!googleAuthConfigured) return <SafeAreaView style={styles.safe}><View style={styles.authPage}><Text style={styles.authTitle}>Google Sign-In needs setup</Text><Text style={styles.description}>Add the Google OAuth client ID for this platform to the mobile app environment, then restart Future.</Text></View></SafeAreaView>;
  return <SafeAreaView style={styles.safe}><ScrollView contentContainerStyle={styles.authPage} keyboardShouldPersistTaps="handled"><View style={styles.authBrand}><Image source={require("../assets/funspot-app-icon.png")} style={styles.logo} resizeMode="contain" /><Text style={styles.brand}>FUTURE</Text></View><Text style={styles.authEyebrow}>YOUR WORK, IN ONE PLACE</Text><Text style={styles.authTitle}>Welcome to Future</Text><Text style={styles.description}>Continue securely with your Google account. Firebase manages your sign-in session.</Text><ActionButton label={working ? "Connecting to Google…" : "Continue with Google"} onPress={()=>{setAuthError("");setWorking(true);void promptAsync().finally(()=>setWorking(false));}} disabled={working || !request}/>{authError ? <Text style={styles.errorText}>{authError}</Text> : null}<Text style={styles.authFootnote}>By continuing, you agree to the Terms &amp; Conditions and Privacy Policy.</Text></ScrollView></SafeAreaView>;
}
export default function App() { return <AuthGate />; }
