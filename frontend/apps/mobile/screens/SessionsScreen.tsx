import { useEffect, useMemo, useRef, useState } from "react";
import { AppState } from "react-native";
import * as Crypto from "expo-crypto";
import NetInfo from "@react-native-community/netinfo";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { queryKeys } from "../../../packages/cache/src/queryKeys";
import { futureQueryClient, invalidateCachesForMutation } from "../../../packages/cache/src/queryClient";
import { clearPrivateCache } from "../../../packages/cache/src/queryClient";
import { nativeQueryPersister } from "../../../packages/cache/src/persistence/nativePersister";
import WorkspaceView from "../views/WorkspaceView";
import SessionPanel from "./ChatsScreen";
import DiscoverScreen from "./DiscoverScreen";
import NotificationsModal from "../modals/NotificationsModal";
import ProfileModal from "../modals/ProfileModal";
import AgentAvatar from "../views/AgentAvatar";
import SessionCard from "../views/SessionCard";
import { GuestArchivePreview, GuestProfilePreview } from "../components/GuestPreview";
import {
  ActivityIndicator,
  Image,
  Pressable,
  Platform,
  SafeAreaView,
  ScrollView,
  StyleSheet,
  Text as NativeText,
  TextInput,
  View,
  type TextProps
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

function Text({ style, ...props }: TextProps) {
  const weight = String(StyleSheet.flatten(style)?.fontWeight ?? "");
  const fontFamily = weight === "500" || weight === "600"
    ? "DMSans_500Medium"
    : ["700", "800", "900", "bold"].includes(weight)
      ? "DMSans_700Bold"
      : "DMSans_400Regular";
  return <NativeText {...props} style={[{ fontFamily }, style]} />;
}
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
let handleAuthExpired: (() => void) | null = null;

import { useIdTokenAuthRequest } from "expo-auth-session/providers/google";
import * as WebBrowser from "expo-web-browser";

import { apiErrorFromResponse, normalizeClientError, reportClientError } from "../../../packages/contracts/src/errors";
import type { Agent, Artifact, Health, Workspace, Chat, ChatDetail, ChatMessage, ProjectMemoryEntry, QoinVectorSnapshot, HandoverContext, ProgressiveMemoryContext, QoinMemoryIndexReceipt, QoinChatMessageIndexReceipt, Notification, NotificationPage } from "../../../packages/contracts/src";


WebBrowser.maybeCompleteAuthSession();

const API_BASE_URL = (process.env.EXPO_PUBLIC_FUTURE_API_URL ?? "https://axon-nyhf.onrender.com").replace(/\/$/, "");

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
      && error.code === "GOOGLE_TOKEN_INVALID"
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

function isPlannerTranscriptStage(stage?: string | null): boolean {
  return /^(planner|planning|discussion|arbiter|checker|verification|verdict|supervisor|final_review|checklist)(?:_|$)/i.test(stage ?? "");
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
  useEffect(() => {
    if (!selected && workspaces.length > 0) setSelected(workspaces[0]);
  }, [selected, workspaces]);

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
  const agents = agentsQuery.data ?? [];
  const chatsQuery = useQuery({ queryKey: queryKeys.chats(user.uid, selected?.id ?? "none"), queryFn: () => request<Chat[]>(`/api/v1/workspaces/${selected!.id}/chats`), enabled: Boolean(selected?.id) });
  const chats = chatsQuery.data ?? [];
  const allChatsQuery = useQuery<Chat[]>({
    queryKey: ["all-workspace-chats", user.uid],
    queryFn: async () => {
      const spaces = workspacesQuery.data ?? await request<Workspace[]>("/api/v1/workspaces");
      const grouped = await Promise.all(spaces.map(workspace =>
        request<Chat[]>(`/api/v1/workspaces/${workspace.id}/chats`)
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
    queryClient.setQueryData<Chat[]>(["all-workspace-chats", user.uid], (current: Chat[] | undefined) => {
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
      queryClient.setQueryData<Chat[]>(["all-workspace-chats", user.uid], (current: Chat[] | undefined) => {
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
  const [mobileChatOpen, setMobileChatOpen] = useState(false);
  const [mobileTab, setMobileTab] = useState<"chats" | "discover">("chats");
  const [globalSearchQuery, setGlobalSearchQuery] = useState("");
  const visibleChats = useMemo(() => {
    const query = globalSearchQuery.trim().toLocaleLowerCase();
    return query ? allChats.filter(chat => chat.title.toLocaleLowerCase().includes(query)) : allChats;
  }, [allChats, globalSearchQuery]);
  const [serviceMatches, setServiceMatches] = useState<{ query: string; people: DiscoverServiceMatch[]; agents: DiscoverAgentMatch[] } | null>(null);
  const [sessionMenuOpen, setSessionMenuOpen] = useState(false);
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
  const [messageDraft, setMessageDraft] = useState("");
  const pendingMessageIdsRef = useRef(new Map<string, string>());
  const [expandedMessages, setExpandedMessages] = useState<Record<string, boolean>>({});
  const [memoryDraft, setMemoryDraft] = useState("");
  const [memoryType, setMemoryType] = useState<ProjectMemoryEntry["type"]>("note");
  const [editingMemoryId, setEditingMemoryId] = useState("");
  const [editMemoryDraft, setEditMemoryDraft] = useState("");
  const [chatTitle, setChatTitle] = useState("");
  const [newChatOpen, setNewChatOpen] = useState(false);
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
      request<Health>("/health").catch(() => null),
      queryClient.fetchQuery({ queryKey: queryKeys.workspaces(user.uid), queryFn: () => request<Workspace[]>("/api/v1/workspaces") })
    ]);
    if (status) setHealth(status);
    let availableWorkspaces = items;
    if (availableWorkspaces.length === 0) {
      const personal = await request<Workspace>("/api/v1/workspaces", {
        method: "POST",
        body: JSON.stringify({ name: "Personal" })
      });
      availableWorkspaces = [personal];
      queryClient.setQueryData(queryKeys.workspaces(user.uid), availableWorkspaces);
      void queryClient.invalidateQueries({ queryKey: ["all-workspace-chats", user.uid] });
    }
    setSelected(current => current ?? availableWorkspaces[0] ?? null);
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
    const agentItems = await queryClient.fetchQuery({ queryKey: queryKeys.agents(user.uid, workspace.id), queryFn: () => request<Agent[]>(`/api/v1/workspaces/${workspace.id}/agents`) });
    const chatItems = await queryClient.fetchQuery({ queryKey: queryKeys.chats(user.uid, workspace.id), queryFn: () => request<Chat[]>(`/api/v1/workspaces/${workspace.id}/chats`) });
    setChats(chatItems);
    setActiveChat(current => current && chatItems.some(chat => chat.id === current) ? current : "");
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
          setMobileChatOpen(true);
        }
      } else if (item.entity_type === "task" && item.workspace_id) {
        const workspace = workspaces.find(candidate => candidate.id === item.workspace_id);
        if (workspace) setSelected(workspace);
        setProfileOpen(true);
      } else {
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

  useEffect(() => {
    refreshNotifications().catch(() => undefined);
  }, []);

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
    const initialPrompt = chatTitle.trim();
    const serviceNeed = extractProfessionalNeed(initialPrompt);
    setServiceMatches(null);
    if (!selected || !initialPrompt || busy) return;
    void perform(async () => {
      const chat = await request<Chat>(`/api/v1/workspaces/${selected.id}/chats`, {
        method: "POST", body: JSON.stringify({ title: initialPrompt.slice(0, 160) })
      });
      setChatTitle("");
      setNewChatOpen(false);
      setChats(current => [chat, ...current]);
      setActiveChat(chat.id);
      setMobileChatOpen(true);
      await request<ChatMessage>(`/api/v1/workspaces/${selected.id}/chats/${chat.id}/messages`, {
        method: "POST",
        body: JSON.stringify({ role: "user", content: initialPrompt, client_message_id: Crypto.randomUUID() })
      });
      if (serviceNeed) {
        const [peopleResult, agentsResult] = await Promise.allSettled([
          request<DiscoverServiceMatch[]>(`/api/v1/explore/people/match?q=${encodeURIComponent(serviceNeed)}&limit=8`),
          request<DiscoverAgentMatch[]>(`/api/v1/explore/agents/match?q=${encodeURIComponent(serviceNeed)}&limit=8`)
        ]);
        setServiceMatches({
          query: serviceNeed,
          people: peopleResult.status === "fulfilled" ? peopleResult.value : [],
          agents: agentsResult.status === "fulfilled" ? agentsResult.value : []
        });
      }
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
      setActiveChat("");
      setMobileChatOpen(false);
      setSessionMenuOpen(false);
    });
  }

  function sendChatMessage() {
    if (!selected || !activeChat || !messageDraft.trim()) return;
    const prompt = messageDraft.trim();
    const pendingKey = `${activeChat}:${prompt}`;
    const pendingMessageIds = pendingMessageIdsRef.current;
    const clientMessageId = pendingMessageIds.get(pendingKey) ?? Crypto.randomUUID();
    pendingMessageIds.set(pendingKey, clientMessageId);
    const serviceNeed = extractProfessionalNeed(prompt);
    setServiceMatches(null);
    const optimistic: ChatMessage = {
      id: `optimistic-${clientMessageId}`, chat_id: activeChat, role: "user", content: prompt,
      created_at: new Date().toISOString(), answered_by: null, index_status: "pending",
    };
    setSendingChats(current => ({ ...current, [activeChat]: true }));
    queryClient.setQueryData<ChatMessage[]>(queryKeys.chatMessages(user.uid, selected.id, activeChat), (current: ChatMessage[] | undefined) => [...(current ?? chatMessages), optimistic]);
    queryClient.setQueryData<ChatDetail>(queryKeys.chat(user.uid, selected.id, activeChat), (current: ChatDetail | undefined) => current ? { ...current, messages: [...current.messages, optimistic] } : current);
    void perform(async () => {
      try {
        const saved = await request<ChatMessage>(`/api/v1/workspaces/${selected.id}/chats/${activeChat}/messages`, {
          method: "POST", body: JSON.stringify({ role: "user", content: prompt, client_message_id: clientMessageId })
        });
        queryClient.setQueryData<ChatMessage[]>(queryKeys.chatMessages(user.uid, selected.id, activeChat), (current: ChatMessage[] | undefined) => (current ?? []).map((message: ChatMessage) => message.id === optimistic.id ? saved : message));
        setMessageDraft("");
        pendingMessageIdsRef.current.delete(pendingKey);
        if (serviceNeed) {
          const [peopleResult, agentsResult] = await Promise.allSettled([
            request<DiscoverServiceMatch[]>(`/api/v1/explore/people/match?q=${encodeURIComponent(serviceNeed)}&limit=8`),
            request<DiscoverAgentMatch[]>(`/api/v1/explore/agents/match?q=${encodeURIComponent(serviceNeed)}&limit=8`)
          ]);
          setServiceMatches({
            query: serviceNeed,
            people: peopleResult.status === "fulfilled" ? peopleResult.value : [],
            agents: agentsResult.status === "fulfilled" ? agentsResult.value : []
          });
        }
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
              <View style={styles.screenHeading}><Pressable onPress={() => setProfileOpen(false)}><Text style={styles.back}>← Back</Text></Pressable><Text style={styles.screenTitle}>Profile & settings</Text><Text style={styles.description}>{profile.email}</Text></View>
              <View style={styles.panel}>
                <View style={styles.profileIdentityMobile}>
                  {profile.photoURL ? <Image source={{uri:profile.photoURL}} style={styles.profileAvatarMobile}/> : <View style={styles.profileAvatarFallback}><Text style={styles.profileAvatarFallbackText}>{(profile.displayName || profile.email || "A").slice(0,1).toUpperCase()}</Text></View>}
                  <View style={{flex:1}}><Text style={styles.rowTitle}>{profile.displayName || profile.email || "Future user"}</Text></View>
                </View>
                <ActionButton label={avatarBusy ? "Uploading photo…" : "Change profile photo"} onPress={changeProfilePhoto} disabled={avatarBusy || busy}/>
                {isNewUser ? <GuestProfilePreview /> : null}
              </View>
            </>
  );

  return (
    <WorkspaceView style={styles.safe}>
      <StatusBar style={resolvedMode === "dark" ? "light" : "dark"} />
      <View style={styles.mobileRoot}>
        {!mobileChatOpen && mobileTab !== "discover" ? <View style={styles.mobileHeader}>
          <View style={styles.mobileHeaderCopy}>
            <Text style={styles.mobileBrand}>Future</Text>
            <Text style={styles.mobileHeaderEyebrow}>INTELLIGENCE SPACE</Text>
          </View>
          <Pressable onPress={() => {setNotificationsOpen(true);void refreshNotifications();}} style={styles.mobileNotificationButton} accessibilityLabel="Notifications"><Text style={styles.mobileNotificationIcon}>🔔</Text>{notificationUnread > 0 ? <Text style={styles.mobileNotificationBadge}>{notificationUnread}</Text> : null}</Pressable>
          {mobileTab === "chats" ? <Pressable onPress={() => setNewChatOpen(value => !value)} style={styles.mobileNewChatButton} accessibilityRole="button" accessibilityLabel="New chat"><Text style={styles.mobileNewChatIcon}>＋</Text></Pressable> : null}
          <Pressable onPress={() => setMenuOpen(value => !value)} style={styles.mobileProfileButton} accessibilityRole="button" accessibilityState={{ expanded: menuOpen }} accessibilityLabel="Open profile menu">
            {profile.photoURL ? <Image source={{uri:profile.photoURL}} style={styles.mobileProfileImage}/> : <Text style={styles.mobileProfileInitial}>{(profile.displayName || profile.email || "A").slice(0,1).toUpperCase()}</Text>}
          </Pressable>
        </View> : null}
        {!mobileChatOpen && mobileTab !== "discover" ? <View style={styles.mobileSearchEntry}>
          <Text style={styles.mobileSearchIcon}>⌕</Text>
          <TextInput
            accessibilityLabel="Search Future"
            value={globalSearchQuery}
            onChangeText={setGlobalSearchQuery}
            placeholder="Search"
            placeholderTextColor={futureTheme.color.textMuted}
            returnKeyType="search"
            autoCapitalize="none"
            autoCorrect={false}
            style={styles.mobileSearchInput}
          />
        </View> : null}

        {mobileChatOpen ? <View style={styles.chatTopBar}>
                <Pressable accessibilityRole="button" accessibilityLabel="Back to chats" onPress={() => { setMobileChatOpen(false); setSessionMenuOpen(false); }} style={styles.chatBackButton}><Text style={styles.chatBackText}>‹</Text></Pressable>
                <Text numberOfLines={1} style={[styles.chatTopTitle, { flex: 1 }]}>{chatDetail?.chat.title ?? allChats.find(chat => chat.id === activeChat)?.title ?? ""}</Text>
                <View style={styles.sessionMenuWrap}>
                  <Pressable accessibilityRole="button" accessibilityLabel="Conversation menu" accessibilityState={{ expanded: sessionMenuOpen }} onPress={() => setSessionMenuOpen(value => !value)} style={styles.sessionMenuTrigger}><Text style={styles.sessionMenuTriggerText}>⋮</Text></Pressable>
                  {sessionMenuOpen ? <View style={styles.sessionMenuPopover}>
                    <Pressable accessibilityRole="button" onPress={() => { setSessionMenuOpen(false); archiveChat(); }} style={styles.sessionMenuAction}><Text style={styles.sessionMenuActionText}>Archive conversation</Text></Pressable>
                  </View> : null}
                </View>
              </View> : null}

        <ScrollView contentContainerStyle={[styles.mobileContent, mobileChatOpen && chatDetail ? styles.chatScreenContent : null]} keyboardShouldPersistTaps="handled">
            {mobileTab === "discover" ? <DiscoverScreen request={request} /> : !selected ? (
            <View style={styles.loadingHome}><ActivityIndicator color={futureTheme.color.accent} /></View>
          ) : (
            <>
            
            {mobileChatOpen && chatDetail ? (
            <>

              <View style={styles.chatTranscript}>
                {conversationMessages.map(message => {
                  const rightAligned = message.role === "user";
                  const agentIdentity = message.author?.agent_id ?? message.answered_by ?? "future";
                  return (
                    <View key={message.id} style={[styles.chatMessageRow, rightAligned && styles.chatUserRow]}>
                      {!rightAligned ? (
                        message.author?.avatar_url
                          ? <Image accessibilityLabel={message.author.display_name} source={{ uri: message.author.avatar_url }} style={styles.agentMessageAvatar} />
                          : <AgentAvatar identity={agentIdentity} size={30} />
                      ) : null}
                      <View style={[styles.messageBubbleMobile, rightAligned && styles.userMessageBubble, !rightAligned && styles.agentMessageBubble]}>
                        <Text style={styles.messageSenderMobile}>{message.role === "user" ? "You" : message.author?.display_name ?? message.answered_by ?? "Future"}</Text>
                        <Text selectable style={[styles.messageTextMobile]} numberOfLines={expandedMessages[message.id] ? undefined : 5}>{message.content}</Text>
                        <View style={{ flexDirection: "row", justifyContent: "flex-end", alignItems: "center", gap: 14 }}>
                          {message.content.split("\n").length > 5 || message.content.length > 420 ? <Pressable onPress={() => setExpandedMessages(current => ({ ...current, [message.id]: !current[message.id] }))}><Text style={{ color: futureTheme.color.link, fontSize: 10, fontWeight: "700" }}>{expandedMessages[message.id] ? "Show less" : "Expand"}</Text></Pressable> : null}
                          <Text style={styles.messageTime}>{new Date(message.created_at).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" })}</Text>
                        </View>
                      </View>
                    </View>
                  );
                })}
                {serviceMatches ? <View style={{ marginVertical: 12, padding: 14, borderRadius: 16, backgroundColor: futureTheme.color.surfaceRaised, gap: 12 }}>
                  <Text style={{ color: futureTheme.color.accent, fontSize: 13, fontWeight: "800" }}>Matches for “{serviceMatches.query}”</Text>
                  <Text style={{ color: futureTheme.color.text, fontSize: 12, fontWeight: "800" }}>People</Text>
                  {serviceMatches.people.length ? serviceMatches.people.map(person => <View key={person.id} style={{ flexDirection: "row", alignItems: "center", gap: 10 }}>
                    {person.avatar_url ? <Image source={{ uri: person.avatar_url }} style={{ width: 38, height: 38, borderRadius: 19 }} /> : <View style={{ width: 38, height: 38, borderRadius: 19, alignItems: "center", justifyContent: "center", backgroundColor: futureTheme.color.selected }}><Text style={{ color: futureTheme.color.accent, fontWeight: "800" }}>{person.display_name.slice(0,1).toUpperCase()}</Text></View>}
                    <View style={{ flex: 1, gap: 3 }}><Text style={{ color: futureTheme.color.text, fontSize: 12, fontWeight: "800" }}>{person.display_name}</Text><Text style={{ color: futureTheme.color.textMuted, fontSize: 10 }}>{person.headline || [...person.services, ...person.skills].slice(0,3).join(" · ") || "Future member"}{person.location ? ` · ${person.location}` : ""}</Text></View>
                    <Pressable onPress={() => void request(`/api/v1/explore/people/${person.id}/follow`, { method: "POST" }).then(() => setServiceMatches(current => current ? { ...current, people: current.people.map(item => item.id === person.id ? { ...item, is_following: !item.is_following } : item) } : current))} style={{ padding: 9, borderRadius: 18, backgroundColor: futureTheme.color.selected }}><Text style={{ color: futureTheme.color.accent, fontSize: 10, fontWeight: "800" }}>{person.is_following ? "Following" : "Connect"}</Text></Pressable>
                  </View>) : <Text style={{ color: futureTheme.color.textMuted, fontSize: 11 }}>No opted-in public profiles matched.</Text>}
                  <Text style={{ color: futureTheme.color.text, fontSize: 12, fontWeight: "800", marginTop: 4 }}>AI agents</Text>
                  {serviceMatches.agents.length ? serviceMatches.agents.map(agent => <View key={agent.id} style={{ flexDirection: "row", alignItems: "center", gap: 10 }}>
                    <View style={{ width: 38, height: 38, borderRadius: 19, alignItems: "center", justifyContent: "center", backgroundColor: futureTheme.color.selected }}><Text style={{ color: futureTheme.color.accent, fontWeight: "900" }}>AI</Text></View>
                    <View style={{ flex: 1, gap: 3 }}><Text style={{ color: futureTheme.color.text, fontSize: 12, fontWeight: "800" }}>{agent.title}</Text><Text numberOfLines={2} style={{ color: futureTheme.color.textMuted, fontSize: 10 }}>{agent.category} · {agent.provider} · {agent.description}</Text></View>
                    <Pressable onPress={() => void request(`/api/v1/explore/agents/${agent.id}/follow`, { method: "POST" }).then(() => setServiceMatches(current => current ? { ...current, agents: current.agents.map(item => item.id === agent.id ? { ...item, is_following: !item.is_following } : item) } : current))} style={{ padding: 9, borderRadius: 18, backgroundColor: futureTheme.color.selected }}><Text style={{ color: futureTheme.color.accent, fontSize: 10, fontWeight: "800" }}>{agent.is_following ? "Following" : "Follow"}</Text></Pressable>
                  </View>) : <Text style={{ color: futureTheme.color.textMuted, fontSize: 11 }}>No published AI agents matched.</Text>}
                  <Pressable onPress={() => { setMobileTab("discover"); setMobileChatOpen(false); }}><Text style={{ color: futureTheme.color.accent, fontSize: 11, fontWeight: "800" }}>Open Discover</Text></Pressable>
                </View> : null}
                {liveAgentPanes.map(pane => {
                  const agent = agents.find(candidate => candidate.id === pane.agent_id);
                  return (
                    <View key={`${pane.agent_id}:${pane.model_id}`} style={{ flexDirection: "row", alignItems: "flex-start", gap: 10, padding: 12, borderRadius: 14, backgroundColor: futureTheme.color.surfaceRaised, marginBottom: 10 }}>
                      {agent?.avatar_url
                        ? <Image accessibilityLabel={agent.display_name} source={{ uri: agent.avatar_url }} style={{ width: 38, height: 38, borderRadius: 13 }} />
                        : <AgentAvatar identity={pane.agent_id} size={38} />}
                      <View style={{ flex: 1, minWidth: 0, gap: 7 }}>
                        <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 8 }}>
                          <Text style={{ color: futureTheme.color.text, fontSize: 12, fontWeight: "800", flexShrink: 1 }}>{agent?.display_name ?? "Agent"}</Text>
                          <View style={{ flexDirection: "row", alignItems: "center", gap: 5 }}>
                            <View style={{ width: 7, height: 7, borderRadius: 4, backgroundColor: futureTheme.color.primary }} />
                            <Text style={{ color: futureTheme.color.primary, fontSize: 9, fontWeight: "800" }}>TYPING</Text>
                          </View>
                        </View>
                        <View style={{ gap: 2 }}>
                          <Text style={{ color: futureTheme.color.textSubtle, fontSize: 8, fontWeight: "800", letterSpacing: 0.8 }}>MODEL</Text>
                          <Text style={{ color: futureTheme.color.text, fontSize: 10 }}>{pane.model_id || "Not reported"}</Text>
                        </View>
                        <View style={{ gap: 2 }}>
                          <Text style={{ color: futureTheme.color.textSubtle, fontSize: 8, fontWeight: "800", letterSpacing: 0.8 }}>RESPONSIBILITY</Text>
                          <Text style={{ color: futureTheme.color.text, fontSize: 10 }}>{pane.stage}{pane.node_ids.length ? ` · ${pane.node_ids.join(", ")}` : ""}</Text>
                        </View>
                        <Text selectable style={{ color: futureTheme.color.text, fontSize: 12, lineHeight: 19 }}>{pane.content}</Text>
                      </View>
                    </View>
                  );
                })}
                {conversationMessages.length === 0 && conversationDeltas.length === 0 ? <Text style={styles.muted}>Start a conversation with Future.</Text> : null}
              </View>
            </>
          ) : (
            <SessionPanel>
              {newChatOpen ? <View style={styles.newChatRow}>
                <TextInput value={chatTitle} onChangeText={setChatTitle} placeholder="Start a conversation…" placeholderTextColor={futureTheme.color.textSubtle} style={[styles.input, styles.newChatInput]} maxLength={160} autoFocus />
                <Pressable accessibilityRole="button" accessibilityLabel="Create conversation" onPress={createChat} disabled={!chatTitle.trim() || busy} style={[styles.newChatSubmit, (!chatTitle.trim() || busy) && styles.disabled]}>
                  <Text style={styles.newChatSubmitText}>➤</Text>
                </Pressable>
              </View> : null}
              {visibleChats.length > 0 ? visibleChats.map(chat => {
                const targetWorkspace = workspaces.find(workspace => workspace.id === chat.workspace_id);
                const involvedAgents = (chat.involved_agents ?? [])
                  .map(id => agents.find(agent => agent.id === id))
                  .filter((agent): agent is Agent => Boolean(agent));
                return (
                  <SessionCard
                    key={chat.id}
                    session={chat}
                    styles={styles}
                    involvedAgents={involvedAgents}
                    workspaceName={targetWorkspace?.name ?? "Future"}
                    active={activeChat === chat.id}
                    onOpen={() => { if (targetWorkspace) setSelected(targetWorkspace); setActiveChat(chat.id); setNewChatOpen(false); setMobileChatOpen(true); setSessionMenuOpen(false); }}
                    onLike={() => toggleChatLike(chat.id)}
                    onArchive={() => archiveChatById(chat.id)}
                  />
                );
              }) : allChats.length === 0 ? <View style={{ gap: 10, paddingVertical: 12 }}><Text style={styles.muted}>No conversations yet.</Text>{isNewUser ? <GuestArchivePreview onUse={topic => { setChatTitle(topic); setNewChatOpen(true); }} /> : null}<Text style={styles.muted}>Start with a topic</Text>{EMPTY_CHAT_TOPICS.map(topic => <Pressable key={topic} onPress={() => { setChatTitle(topic); setNewChatOpen(true); }}><Text style={{ color: futureTheme.color.text, fontSize: 13, paddingVertical: 5 }}>{topic}</Text></Pressable>)}</View> : <Text style={styles.muted}>No matching conversations.</Text>}
            </SessionPanel>
            )}
            </>
          )}
        </ScrollView>

        {!profileOpen && !mobileChatOpen ? <View style={styles.bottomNavigation} accessibilityLabel="Primary navigation">
          <Pressable accessibilityRole="button" accessibilityLabel="Chats" accessibilityState={{ selected: mobileTab === "chats" }} onPress={() => { setMobileTab("chats"); setMobileChatOpen(false); setNewChatOpen(false); }} style={[styles.bottomNavigationItem, mobileTab === "chats" && styles.bottomNavigationItemActive]}><Text style={[styles.bottomNavigationIcon, mobileTab === "chats" && styles.bottomNavigationIconActive]}>▤</Text></Pressable>
          <Pressable accessibilityRole="button" accessibilityLabel="Discover" accessibilityState={{ selected: mobileTab === "discover" }} onPress={() => { setMobileTab("discover"); setMobileChatOpen(false); setNewChatOpen(false); }} style={[styles.bottomNavigationItem, mobileTab === "discover" && styles.bottomNavigationItemActive]}><Text style={[styles.bottomNavigationIcon, mobileTab === "discover" && styles.bottomNavigationIconActive]}>⌕</Text></Pressable>
        </View> : null}

        {mobileChatOpen && chatDetail ? <View style={styles.chatComposerDock}>
          <TextInput value={messageDraft} onChangeText={setMessageDraft} placeholder="Message…" placeholderTextColor={futureTheme.color.textSubtle} style={[styles.input, styles.multiline, styles.chatMessageInput]} multiline />
          <Pressable accessibilityRole="button" accessibilityLabel={progressLabel || "Send message"} accessibilityState={{ busy: Boolean(progressLabel), disabled: !messageDraft.trim() || chatSending }} onPress={sendChatMessage} disabled={!messageDraft.trim() || chatSending} style={[styles.sendMessageButton, progressLabel ? styles.sendMessageButtonProgress : null, (!messageDraft.trim() || chatSending) && styles.disabled]}>
            {progressLabel ? <><ActivityIndicator size="small" color={futureTheme.color.accentText} /><Text numberOfLines={1} style={styles.sendMessageProgressText}>{progressLabel}</Text></> : <Text style={styles.sendMessageIcon}>➤</Text>}
          </Pressable>
        </View> : null}

        {menuOpen ? <View style={styles.mobileMenu} accessibilityLabel="App menu">
          
          <Pressable disabled style={[styles.mobileMenuItem, styles.disabled]} accessibilityState={{ disabled: true }}><Text style={styles.mobileMenuItemText}>Add agent</Text></Pressable>
          <Pressable style={styles.mobileMenuItem} onPress={() => { setProfileOpen(true); setMenuOpen(false); }}><Text style={styles.mobileMenuItemText}>Profile & settings</Text></Pressable>
          <Pressable style={styles.mobileMenuItem} onPress={() => { setMenuOpen(false); onSignOut(); }}><Text style={[styles.mobileMenuItemText, { color: futureTheme.color.errorText }]}>Sign out</Text></Pressable>
        </View> : null}

        {selected && !profileOpen ? (
          <>

          </>
        ) : null}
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
  brand: { marginLeft: 11, color: futureTheme.color.accent, fontSize: 12, fontWeight: "800", letterSpacing: 0 },
  version: { marginLeft: "auto", backgroundColor: futureTheme.color.surfaceRaised, borderRadius: 20, paddingHorizontal: 10, paddingVertical: 5 },
  versionText: { color: futureTheme.color.accent, fontSize: 10, fontWeight: "700" },
  eyebrow: { color: futureTheme.color.accent, fontSize: 10, letterSpacing: 1.5, fontWeight: "700" },
  title: { color: futureTheme.color.text, fontSize: 34, fontWeight: "800", letterSpacing: -1.2, marginTop: 12 },
  description: { color: futureTheme.color.textMuted, fontSize: 12, lineHeight: 18, marginTop: 10, marginBottom: 18 },
  panel: { backgroundColor: futureTheme.color.surface, borderRadius: 17, padding: 17, marginTop: 14, borderWidth: 1, borderColor: futureTheme.color.border },
  panelTitle: { color: futureTheme.color.text, fontSize: 12, fontWeight: "700", marginBottom: 13 },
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
  rowTitle: { color: futureTheme.color.text, fontSize: 14, fontWeight: "600" },
  rowMeta: { color: futureTheme.color.textMuted, fontSize: 10, lineHeight: 15, marginTop: 4 },
  muted: { color: futureTheme.color.textSubtle, fontSize: 11, lineHeight: 17, marginTop: 10 },
  fieldLabel: { color: futureTheme.color.textMuted, fontSize: 11, fontWeight: "700", letterSpacing: 0, marginBottom: 8 },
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

  bottomNavigation: { position: "absolute", zIndex: 60, bottom: 14, alignSelf: "center", flexDirection: "row", alignItems: "center", gap: 5, padding: 5, borderRadius: 999, backgroundColor: futureTheme.color.surfaceRaised, borderWidth: 1, borderColor: futureTheme.color.border, elevation: 14, shadowColor: futureTheme.effects.shadow, shadowOpacity: 0.22, shadowRadius: 16, shadowOffset: { width: 0, height: 5 } },
  bottomNavigationAboveComposer: { bottom: 86 },
  bottomNavigationItem: { width: 52, height: 48, borderRadius: 999, alignItems: "center", justifyContent: "center" },
  bottomNavigationItemActive: { backgroundColor: futureTheme.color.selected },
  bottomNavigationIcon: { color: futureTheme.color.textMuted, fontSize: 23, fontWeight: "700" },
  bottomNavigationIconActive: { color: futureTheme.color.accent },
  mobileRoot: { flex:  1, backgroundColor: futureTheme.color.canvas },
  mobileHeader: { minHeight: 64, paddingHorizontal: 16, flexDirection: "row", alignItems: "center", gap: 11, backgroundColor: futureTheme.color.canvas },
  mobileMenuButton: { width: 34, height: 38, borderRadius: 19, alignItems: "center", justifyContent: "center", backgroundColor: "transparent" },
  mobileMenuIcon: { color: futureTheme.color.link, fontSize: 19, fontWeight: "700" },
  mobileMenu: { position: "absolute", zIndex: 42, top: 60, left: 12, width: 224, padding: 7, borderRadius: 15, backgroundColor: futureTheme.color.surfaceRaised, elevation: 20, shadowColor: futureTheme.effects.shadow, shadowOpacity: 0.3, shadowRadius: 14, shadowOffset: { width: 0, height: 6 } },
  mobileMenuItem: { minHeight: 43, justifyContent: "center", paddingHorizontal: 13, borderRadius: 10 },
  mobileMenuItemText: { color: futureTheme.color.text, fontSize: 12, fontWeight: "700" },
   mobileBrandMarkText: { color: futureTheme.color.text, fontSize: 18, fontWeight: "900" },
  mobileHeaderCopy: { flex: 1, gap: 2 },
  mobileHeaderEyebrow: { color: futureTheme.color.textMuted, fontSize: 8, fontWeight: "800", letterSpacing: 2.1 },
  mobileSearchEntry: { minHeight: 43, marginHorizontal: 14, marginTop: 5, marginBottom: 8, paddingHorizontal: 14, borderRadius: 22, flexDirection: "row", alignItems: "center", gap: 10, backgroundColor: futureTheme.color.surfaceRaised },
  mobileSearchInput: { flex: 1, minWidth: 0, minHeight: 42, padding: 0, color: futureTheme.color.text, fontSize: 12 },
  mobileSearchIcon: { color: futureTheme.color.textMuted, fontSize: 17, lineHeight: 20 },
  mobileSearchPlaceholder: { color: futureTheme.color.textMuted, fontSize: 12 },
  mobileHomeHeading: { paddingHorizontal: 3, paddingTop: 18, paddingBottom: 13, gap: 5 },
  mobileHomeEyebrow: { color: futureTheme.color.accent, fontSize: 10, fontWeight: "900", letterSpacing: 2 },
  mobileHomeTitle: { color: futureTheme.color.text, fontSize: 21, fontWeight: "800", letterSpacing: -0.5 },
  mobileBrand: { color: futureTheme.color.accent, fontSize: 11, fontWeight: "700", letterSpacing: 0 },
   mobileProfileButton: { width: 34, height: 34, borderRadius: 19, backgroundColor: "transparent", alignItems: "center", justifyContent: "center", overflow: "hidden" },
  mobileNotificationButton: { width: 32, height: 32, borderRadius: 18, backgroundColor: "transparent", alignItems: "center", justifyContent: "center" },
  mobileNotificationIcon: { color: futureTheme.color.link, fontSize: 14 },
  mobileNotificationBadge: { position: "absolute", top: -4, right: -4, minWidth: 17, height: 17, borderRadius: 9, paddingHorizontal: 4, backgroundColor: futureTheme.color.primary, color: futureTheme.color.text, fontSize: 8, fontWeight: "900", textAlign: "center", textAlignVertical: "center" },
  mobileProfileImage: { width: 34, height: 34, borderRadius: 19 },
  mobileProfileInitial: { color: futureTheme.color.accent, fontSize: 14, fontWeight: "800" },
  mobileContent: { paddingHorizontal: 13, paddingTop: 10, paddingBottom: 112 },
  screenHeading: { marginBottom: 15, gap: 6 },
  screenTitle: { color: futureTheme.color.text, fontSize: 23, fontWeight: "700", letterSpacing: -0.4 },
  profileIdentityMobile: { flexDirection: "row", alignItems: "center", gap: 12, marginBottom: 18 },
  profileMetricsMobile: { gap: 8, paddingVertical: 14, marginBottom: 14, borderTopWidth: 1, borderTopColor: futureTheme.color.border, borderBottomWidth: 1, borderBottomColor: futureTheme.color.border },
  profileAvatarMobile: { width: 48, height: 48, borderRadius: 24 },
  profileAvatarFallback: { width: 48, height: 48, borderRadius: 24, backgroundColor: futureTheme.color.selected, alignItems: "center", justifyContent: "center" },
  profileAvatarFallbackText: { color: futureTheme.color.accent, fontSize: 18, fontWeight: "800" },
  mobileStatsGrid: { flexDirection: "row", flexWrap: "wrap", gap: 8, marginBottom: 20 },
  mobileStat: { width: "31%", minHeight: 65, borderRadius: 12, padding: 10, backgroundColor: futureTheme.color.surfaceRaised, justifyContent: "center", gap: 3 },
  mobileStatValue: { color: futureTheme.color.text, fontSize: 19, fontWeight: "800" },
  mobileStatLabel: { color: futureTheme.color.textMuted, fontSize: 9 },
  chatCardMobile: { width: "100%", paddingHorizontal: 4, paddingVertical: 16, borderRadius: 0, borderWidth: 0, backgroundColor: "transparent", marginBottom: 4, gap: 8 },
  chatCardMobileHeader: { flexDirection: "row", alignItems: "center", gap: 11 },
  chatCardMobileAvatar: { width: 46, height: 46, borderRadius: 23, backgroundColor: futureTheme.color.primary, alignItems: "center", justifyContent: "center" },
  chatCardMobileAvatarText: { color: futureTheme.color.primaryText, fontSize: 15, fontWeight: "800" },
  chatCardMobileTitle: { color: futureTheme.color.text, fontSize: 15, fontWeight: "700" },
  chatCardMobileAgent: { color: futureTheme.color.textMuted, fontSize: 10, marginTop: 4 },
  chatCardMobileTime: { color: futureTheme.color.textSubtle, fontSize: 10, maxWidth: 86, textAlign: "right" },
  chatCardMobilePreview: { color: futureTheme.color.textMuted, fontSize: 10, lineHeight: 14 },
  chatCardMobileProgress: { width: "100%", height: 4, overflow: "hidden", borderRadius: 999, backgroundColor: futureTheme.color.borderStrong },
  chatCardMobileProgressFill: { height: 4, borderRadius: 999, backgroundColor: futureTheme.color.primary },
  chatCardMobileFooter: { flexDirection: "row", justifyContent: "space-between", alignItems: "center", gap: 8 },
  chatCardMobileActions: { flexDirection: "row", alignItems: "center", gap: 13 },
  chatUnreadCount: { minWidth: 19, height: 19, overflow: "hidden", borderRadius: 10, textAlign: "center", textAlignVertical: "center", paddingHorizontal: 5, backgroundColor: futureTheme.color.primary, color: futureTheme.color.primaryText, fontSize: 9, fontWeight: "900" },
  chatCardMobileLike: { color: futureTheme.color.link, fontSize: 16, fontWeight: "800" },
  chatCardMobileArchive: { color: futureTheme.color.textMuted, fontSize: 9, fontWeight: "700" },
  chatCardMobileMeta: { color: futureTheme.color.textMuted, fontSize: 8, flex: 1 },
  chatCardMobileOpen: { color: futureTheme.color.link, fontSize: 11, fontWeight: "700" },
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
  exploreActionText: { color: futureTheme.color.link, fontSize: 11, fontWeight: "700" },
  notificationsList: { gap: 8, paddingBottom: 20 },
  notificationItemMobile: { padding: 12, borderRadius: 12, backgroundColor: futureTheme.color.surfaceRaised, gap: 5 },
  notificationReadMobile: { opacity: 0.65 },
  notificationTime: { color: futureTheme.color.textSubtle, fontSize: 9 },
 
  chatRow: { flexDirection: "row", alignItems: "center", gap: 11, minHeight: 68, paddingVertical: 10, paddingHorizontal: 8, borderBottomWidth: 1, borderBottomColor: futureTheme.color.border },
  chatCard: { width: "100%", paddingHorizontal: 4, paddingVertical: 14, marginBottom: 2, gap: 5, backgroundColor: futureTheme.color.canvas, borderWidth: 0 },
  chatCardHeader: { flexDirection: "row", alignItems: "center", gap: 11 },
  chatRowAvatar: { width: 44, height: 44, borderRadius: 22, alignItems: "center", justifyContent: "center", backgroundColor: futureTheme.color.surfaceRaised, overflow: "hidden" },
  chatRowAvatarText: { color: futureTheme.color.primary, fontSize: 16, fontWeight: "800" },
  chatRowCopy: { flex: 1, minWidth: 0, gap: 4 },
  chatRowTitle: { color: futureTheme.color.text, fontSize: 15, fontWeight: "700", lineHeight: 19 },
  chatRowPreview: { color: futureTheme.color.textMuted, fontSize: 10, lineHeight: 14 },
  chatRowTime: { color: futureTheme.color.textSubtle, fontSize: 10 },
  chatCardAgentCount: { color: futureTheme.color.textMuted, fontSize: 10, marginTop: 3 },
  chatCardProgress: { width: "100%", height: 3, borderRadius: 999, overflow: "hidden", backgroundColor: futureTheme.color.surfaceRaised },
  chatCardProgressFill: { width: "0%", height: 3, borderRadius: 999, backgroundColor: futureTheme.color.textSubtle, opacity: 0.45 },
  chatCardProgressRunning: { width: "38%", backgroundColor: futureTheme.color.accent },
  chatCardFooter: { flexDirection: "row", justifyContent: "space-between", alignItems: "center", gap: 8 },
  chatCardStatus: { color: futureTheme.color.textMuted, fontSize: 9, fontWeight: "700" },
  chatCardOpen: { color: futureTheme.color.accent, fontSize: 9, fontWeight: "800", letterSpacing: 0.5 },  chatScreenContent: { flexGrow: 1, paddingHorizontal: 0, paddingTop: 0, paddingBottom: 112 },
  chatTopBar: { minHeight: 66, paddingHorizontal: 16, flexDirection: "row", alignItems: "center", gap: 14, backgroundColor: futureTheme.color.canvas, borderBottomWidth: StyleSheet.hairlineWidth, borderBottomColor: futureTheme.color.border },
  chatBackButton: { width: 38, height: 42, justifyContent: "center", alignItems: "flex-start" },
  chatBackText: { color: futureTheme.color.text, fontSize: 34, lineHeight: 38 },
  chatTopTitle: { color: futureTheme.color.text, fontSize: 14, fontWeight: "700", letterSpacing: 0 },
   chatTranscript: { flexGrow: 1, paddingHorizontal: 15, paddingTop: 18, paddingBottom: 132, gap: 20 },
  chatMessageRow: { flexDirection: "row", alignItems: "flex-start", gap: 10, width: "100%" },
  chatUserRow: { justifyContent: "flex-end" },
  agentMessageAvatar: { width: 30, height: 30, borderRadius: 10, marginTop: 2, backgroundColor: futureTheme.color.surfaceRaised },
  agentMessageAvatarFallback: { width: 30, height: 30, borderRadius: 15, marginTop: 2, backgroundColor: futureTheme.color.primary, alignItems: "center", justifyContent: "center" },
  agentMessageAvatarText: { color: futureTheme.color.primaryText, fontSize: 12, fontWeight: "800" },
  messageBubbleMobile: { maxWidth: "88%", paddingVertical: 5, paddingHorizontal: 2, borderRadius: 0, backgroundColor: "transparent", marginBottom: 0, gap: 6, flexShrink: 1 },
  agentMessageBubble: { flex: 1, maxWidth: "100%" },
  userMessageBubble: { maxWidth: "88%", padding: 5, borderRadius: 0, borderBottomRightRadius: 0, backgroundColor: "transparent" },
  messageSenderMobile: { color: futureTheme.color.link, fontSize: 11, fontWeight: "700" },
  messageTextMobile: { color: futureTheme.color.text, fontSize: 14, lineHeight: 22 },
  messageTime: { color: futureTheme.color.textSubtle, fontSize: 9, marginTop: 2 },
  memoryTypeRow: { flexDirection: "row", flexWrap: "wrap", gap: 7, marginBottom: 8 },
  memoryTypeChip: { paddingHorizontal: 9, paddingVertical: 7, borderRadius: 18, backgroundColor: futureTheme.color.surfaceRaised },
  newChatRow: { flexDirection: "row", alignItems: "center", gap: 8, marginBottom: 13 },
  newChatInput: { flex: 1, marginBottom: 0 },
  newChatSubmit: { width: 46, height: 46, borderRadius: 23, alignItems: "center", justifyContent: "center", backgroundColor: futureTheme.color.accent },
  newChatSubmitText: { color: futureTheme.color.accentText, fontSize: 20, fontWeight: "800" },
  loadingHome: { flex: 1, alignItems: "center", justifyContent: "center", padding: 36 },
  mobileNewChatButton: { width: 36, height: 36, alignItems: "center", justifyContent: "center", backgroundColor: "transparent" },
  mobileNewChatIcon: { color: futureTheme.color.link, fontSize: 21, fontWeight: "400" },
  chatComposerDock: { position: "absolute", zIndex: 35, left: 0, right: 0, bottom: 0, flexDirection: "row", alignItems: "center", gap: 10, paddingHorizontal: 14, paddingTop: 10, paddingBottom: 16, borderTopWidth: 0, borderTopColor: "transparent", backgroundColor: futureTheme.color.canvas },
  chatMessageInput: { flex: 1, minHeight: 48, maxHeight: 124, marginBottom: 0, borderWidth: 0, borderRadius: 26, paddingHorizontal: 18, paddingVertical: 12, backgroundColor: futureTheme.color.canvas },
  sendMessageButton: { width: 48, height: 48, borderRadius: 24, alignItems: "center", justifyContent: "center", backgroundColor: futureTheme.color.accent },
  sendMessageButtonProgress: { width: "auto", minWidth: 150, maxWidth: 190, paddingHorizontal: 15, flexDirection: "row", gap: 8, borderRadius: 24 },
  sendMessageProgressText: { color: futureTheme.color.accentText, fontSize: 11, fontWeight: "800", flexShrink: 1 },
  sendMessageIcon: { color: futureTheme.color.accentText, fontSize: 23, fontWeight: "800", lineHeight: 27 },
  sessionMenuWrap: { position: "relative", zIndex: 50 },
  sessionMenuTrigger: { width: 38, height: 38, borderRadius: 19, alignItems: "center", justifyContent: "center" },
  sessionMenuTriggerText: { color: futureTheme.color.textMuted, fontSize: 20, fontWeight: "800", letterSpacing: 1 },
  sessionMenuPopover: { position: "absolute", top: 42, right: 0, width: 250, padding: 13, borderRadius: 14, backgroundColor: futureTheme.color.canvas, borderWidth: 1, borderColor: futureTheme.color.border, elevation: 18, shadowColor: futureTheme.effects.shadow, shadowOpacity: 0.24, shadowRadius: 14, shadowOffset: { width: 0, height: 5 } },
  sessionMenuTitle: { color: futureTheme.color.text, fontSize: 12, fontWeight: "800", marginBottom: 7 },
  sessionMenuMeta: { color: futureTheme.color.textMuted, fontSize: 10, marginBottom: 4 },
  sessionMenuAction: { marginTop: 10, paddingVertical: 10, paddingHorizontal: 8, borderRadius: 9, backgroundColor: futureTheme.color.surfaceRaised },
  sessionMenuActionText: { color: futureTheme.color.text, fontSize: 11, fontWeight: "700" },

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
  return <SafeAreaView style={styles.safe}><ScrollView contentContainerStyle={styles.authPage} keyboardShouldPersistTaps="handled"><View style={styles.authBrand}><Image source={require("../assets/funspot-app-icon.png")} style={styles.logo} resizeMode="contain" /><Text style={styles.brand}>Future</Text></View><Text style={styles.authEyebrow}>YOUR WORK, IN ONE PLACE</Text><Text style={styles.authTitle}>Welcome to Future</Text><Text style={styles.description}>Continue securely with your Google account. Firebase manages your sign-in session.</Text><ActionButton label={working ? "Connecting to Google…" : "Continue with Google"} onPress={()=>{setAuthError("");setWorking(true);void promptAsync().finally(()=>setWorking(false));}} disabled={working || !request}/>{authError ? <Text style={styles.errorText}>{authError}</Text> : null}<Text style={styles.authFootnote}>By continuing, you agree to the Terms &amp; Conditions and Privacy Policy.</Text></ScrollView></SafeAreaView>;
}
export default function App() { return <AuthGate />; }
