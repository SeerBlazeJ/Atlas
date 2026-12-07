import { useState, useRef, useEffect } from "react";
import "./App.css";
import useChat from "./hooks/useChat.js";
import useToast from "./hooks/useToast.js";
import Toast from "./components/Toast.jsx";
import Sidebar from "./components/Sidebar.jsx";
import TopBar from "./components/TopBar.jsx";
import MessageList from "./components/MessageList.jsx";
import Composer from "./components/Composer.jsx";
import SettingsPanel from "./components/SettingsPanel.jsx";
import ResearchPanel from "./components/ResearchPanel.jsx";
import AuthScreen from "./components/AuthScreen.jsx";
import AdminDashboard from "./components/AdminDashboard.jsx";
import RemindersPanel from "./components/RemindersPanel.jsx";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { isPermissionGranted, requestPermission } from "@tauri-apps/plugin-notification";

function Workspace({ session, onLogout }) {
  const { toasts, addToast, removeToast } = useToast();
  const [input, setInput] = useState("");
  const [sidebarOpen, setSidebarOpen] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [remindersOpen, setRemindersOpen] = useState(false);
  const [uiPreferences, setUiPreferences] = useState({ theme: "dark", send_on_enter: true, auto_send_voice: false, speak_responses: true });
  const drafts = useRef({});
  const prevChatId = useRef(null);

  const {
    models,
    selectedModel,
    setSelectedModel,
    thinking,
    setThinking,
    runtimeSettings,
    setRuntimeSettings,
    chatList,
    activeChatId,
    activeMessages,
    chatActivity,
    isStreaming,
    loadingChat,
    endRef,
    inputRef,
    openChat,
    startNewChat,
    send,
    stopGeneration,
    renameChat,
    deleteChat,
  } = useChat(addToast, session.token);
  const [preferencesLoaded, setPreferencesLoaded] = useState(false);
  useEffect(() => {
    try {
      const saved = session.account?.preferences_json ? JSON.parse(session.account.preferences_json) : {};
      if (saved.runtime_settings && typeof saved.runtime_settings === "object") {
        setRuntimeSettings((current) => ({ ...current, ...saved.runtime_settings }));
      }
      setUiPreferences({
        theme: ["dark", "light", "system"].includes(saved.theme) ? saved.theme : "dark",
        send_on_enter: typeof saved.send_on_enter === "boolean" ? saved.send_on_enter : true,
        auto_send_voice: typeof saved.auto_send_voice === "boolean" ? saved.auto_send_voice : false,
        speak_responses: typeof saved.speak_responses === "boolean" ? saved.speak_responses : true,
      });
    } catch { /* malformed or absent preferences fall back to local defaults */ }
    setPreferencesLoaded(true);
  }, [session.token]);
  useEffect(() => {
    if (!preferencesLoaded) return;
    invoke("user_update_preferences", { sessionToken: session.token, preferencesJson: JSON.stringify({ ...uiPreferences, runtime_settings: runtimeSettings }) }).catch(() => {});
  }, [runtimeSettings, uiPreferences, session.token, preferencesLoaded]);

  useEffect(() => {
    document.documentElement.dataset.theme = uiPreferences.theme || "dark";
  }, [uiPreferences.theme]);

  // Request native notification permission once per authenticated app session. The Rust
  // scheduler emits the same event for an in-app fallback when OS notifications are denied.
  useEffect(() => {
    let unlisten;
    let active = true;
    (async () => {
      try {
        unlisten = await listen("reminder-fired", (event) => {
          if (!active) return;
          const title = event.payload?.title || "Reminder due";
          addToast(`Reminder: ${title}`, "info");
        });
        let granted = await isPermissionGranted();
        if (!granted) granted = (await requestPermission()) === "granted";
        if (!granted) addToast("System notifications are disabled. Atlas will still show reminder alerts in the app.", "info");
      } catch (error) {
        console.warn("Notification permission unavailable:", error);
        addToast("Native notifications are unavailable; in-app reminder alerts will still work.", "info");
      }
    })();
    return () => { active = false; if (unlisten) unlisten(); };
  }, [session.token, addToast]);

  // Save draft on every input change (avoids stale closure)
  useEffect(() => {
    if (prevChatId.current !== null) {
      drafts.current[prevChatId.current] = input;
    }
  }, [input]);

  // Restore draft when switching chats
  useEffect(() => {
    if (activeChatId === prevChatId.current) return;
    prevChatId.current = activeChatId;
    const saved = drafts.current[activeChatId] || "";
    setInput(saved);
    // Reset textarea height after React re-renders with new value
    requestAnimationFrame(() => {
      if (inputRef.current) {
        if (saved) {
          inputRef.current.style.height = Math.min(inputRef.current.scrollHeight, 180) + "px";
        } else {
          inputRef.current.style.height = "21px";
        }
      }
    });
  }, [activeChatId]);

  const handleSend = (textOverride) => {
    const messageText = typeof textOverride === "string" ? textOverride : input;
    if (!messageText.trim()) return;
    send(messageText, setInput);
    drafts.current[activeChatId] = "";
    if (inputRef.current) {
      inputRef.current.style.height = "21px";
    }
  };

  return (
    <div className="app">
      <div className="toast-container">
        {toasts.map((t) => (
          <Toast key={t.id} message={t.message} type={t.type} onClose={() => removeToast(t.id)} />
        ))}
      </div>

      <Sidebar
        chatList={chatList}
        activeChatId={activeChatId}
        onOpenChat={openChat}
        onNewChat={startNewChat}
        onRenameChat={renameChat}
        onDeleteChat={deleteChat}
        username={session.account.username}
        onOpenSettings={() => setSettingsOpen(true)}
        onOpenReminders={() => setRemindersOpen(true)}
        isStreaming={isStreaming}
        open={sidebarOpen}
        onClose={() => setSidebarOpen(false)}
      />

      <main className="main">
        <TopBar
          selectedModel={selectedModel}
          models={models}
          onSelectModel={setSelectedModel}
          onToggleSidebar={() => setSidebarOpen(true)}
          onOpenSettings={() => setSettingsOpen(true)}
        />

        <MessageList
          messages={activeMessages}
          toolCalls={chatActivity?.chatId === activeChatId ? chatActivity.tool_calls : []}
          isStreaming={isStreaming}
          loadingChat={loadingChat}
          endRef={endRef}
        />

        <Composer
          input={input}
          setInput={setInput}
          isStreaming={isStreaming}
          selectedModel={selectedModel}
          onSend={handleSend}
          onStop={stopGeneration}
          inputRef={inputRef}
          thinking={thinking}
          onToggleThinking={() => setThinking((p) => !p)}
          addToast={addToast}
          sendOnEnter={uiPreferences.send_on_enter}
          autoSendVoice={uiPreferences.auto_send_voice}
        />
      </main>
      <ResearchPanel
        chatId={activeChatId && !activeChatId.startsWith("pending_") ? activeChatId : null}
        researchQueries={chatActivity?.chatId === activeChatId ? chatActivity.research_queries : []}
      />
      {remindersOpen && <RemindersPanel sessionToken={session.token} onClose={() => setRemindersOpen(false)} addToast={addToast} />}
      <SettingsPanel
        open={settingsOpen}
        onClose={() => setSettingsOpen(false)}
        settings={runtimeSettings}
        onChange={setRuntimeSettings}
        selectedModel={selectedModel}
        capabilities={selectedModel?.capabilities}
        account={session.account}
        preferences={uiPreferences}
        onPreferencesChange={(key, value) => setUiPreferences((current) => ({ ...current, [key]: value }))}
        onLogout={onLogout}
        onOpenReminders={() => { setSettingsOpen(false); setRemindersOpen(true); }}
      />
    </div>
  );
}

function App() {
  const [session, setSession] = useState(null);
  const handleLogout = async () => {
    if (session?.token) { try { await invoke("auth_logout", { sessionToken: session.token }); } catch {} }
    setSession(null);
  };
  if (!session) return <AuthScreen onAuthenticated={setSession} />;
  if (session.account?.user_type === "admin") return <AdminDashboard session={session} onLogout={handleLogout} />;
  return <Workspace session={session} onLogout={handleLogout} />;
}

export default App;
