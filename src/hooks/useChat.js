import { useState, useRef, useEffect, useCallback } from "react";
import { invoke, Channel } from "@tauri-apps/api/core";
import { OPENROUTER_ID_MAP, DEFAULT_RUNTIME_SETTINGS } from "../constants/models.js";

const STOPPED_TEXT = "*Generation stopped.*";

export default function useChat(addToast, sessionToken) {
  const [models, setModels] = useState([]);
  const [selectedModel, setSelectedModel] = useState(null);
  const [runtimeSettings, setRuntimeSettings] = useState(() => ({ ...DEFAULT_RUNTIME_SETTINGS }));
  const [settingsForModel, setSettingsForModel] = useState(null);
  const thinking = !!selectedModel?.capabilities?.thinking_always ||
    (runtimeSettings.thinking_mode !== "auto" && runtimeSettings.thinking_mode !== "disabled");
  const setThinking = useCallback((updater) => {
    setRuntimeSettings((prev) => {
      const current = prev.thinking_mode === "enabled" || ["low", "medium", "high"].includes(prev.thinking_mode);
      const next = typeof updater === "function" ? updater(current) : updater;
      return { ...prev, thinking_mode: next ? "enabled" : "disabled" };
    });
  }, []);
  const [chatList, setChatList] = useState([]);
  const [activeChatId, setActiveChatId] = useState(null);
  const [activeMessages, setActiveMessages] = useState([]);
  const [chatActivity, setChatActivity] = useState({ chatId: null, tool_calls: [], research_queries: [] });
  const [isStreaming, setIsStreaming] = useState(false);
  const [loadingChat, setLoadingChat] = useState(false);

  const endRef = useRef(null);
  const inputRef = useRef(null);
  // Monotonic turn id: every send() claims one; stopGeneration bumps it, which invalidates
  // the abandoned turn's stream handler and completion callbacks without awaiting them.
  const turnSeqRef = useRef(0);
  const stoppedRef = useRef(false);
  const activeBotIdRef = useRef(null);

  const scroll = useCallback(() => {
    endRef.current?.scrollIntoView({ behavior: "smooth" });
  }, []);

  useEffect(() => {
    scroll();
  }, [activeMessages, isStreaming, scroll]);

  useEffect(() => {
    inputRef.current?.focus();
  }, [activeChatId]);

  // Keep runtime parameters per model so switching from a reasoning model to a fast model
  // does not silently carry incompatible settings across.
  useEffect(() => {
    if (!selectedModel?.name) return;
    setSettingsForModel(null);
    let loaded = { ...DEFAULT_RUNTIME_SETTINGS };
    try {
      const saved = localStorage.getItem(`atlas-runtime-settings:${selectedModel.name}`);
      if (saved) loaded = { ...loaded, ...JSON.parse(saved) };
      else {
        // One-time migration from the earlier global settings key.
        const legacy = localStorage.getItem("atlas-runtime-settings");
        if (legacy) loaded = { ...loaded, ...JSON.parse(legacy) };
      }
    } catch { /* retain defaults when settings are malformed */ }
    setRuntimeSettings(loaded);
    setSettingsForModel(selectedModel.name);
  }, [selectedModel?.name]);

  // Load the selected local model's advertised thinking controls from Ollama `/api/show`.
  useEffect(() => {
    if (!selectedModel || selectedModel.cloud) return;
    let cancelled = false;
    invoke("get_model_capabilities", { model: selectedModel.name })
      .then((capabilities) => {
        if (cancelled) return;
        setSelectedModel((current) => current?.name === selectedModel.name ? { ...current, capabilities } : current);
        if ((capabilities?.thinking_always && !capabilities?.thinking_levels) || !capabilities?.thinking) {
          setRuntimeSettings((prev) => ({ ...prev, thinking_mode: "auto" }));
        }
      })
      .catch(() => {});
    return () => { cancelled = true; };
  }, [selectedModel?.name, selectedModel?.cloud]);

  useEffect(() => {
    if (!selectedModel?.name || settingsForModel !== selectedModel.name) return;
    try { localStorage.setItem(`atlas-runtime-settings:${selectedModel.name}`, JSON.stringify(runtimeSettings)); } catch { /* storage may be unavailable */ }
  }, [runtimeSettings, selectedModel?.name, settingsForModel]);

  // Load models on mount
  useEffect(() => {
    const loadModels = async () => {
      try {
        const raw = await invoke("list_models");
        const parsed = (raw || []).map(([name, provider]) => ({
          name,
          provider: typeof provider === "string" ? provider : "Ollama",
          cloud: typeof provider === "string" ? provider === "OpenRouter" : false,
        }));
        setModels(parsed);
        if (parsed.length > 0) {
          // Prefer Qwen3.5-4B as Atlas's default local driver when it is installed.
          // Keep the user's ability to select another installed model from the model picker.
          const preferred = parsed.find((m) => !m.cloud && /^qwen3\.5:4b(?:$|[-_])/i.test(m.name));
          setSelectedModel(preferred || parsed.find((m) => !m.cloud) || parsed[0]);
        }
      } catch {
        addToast("Failed to load models", "error");
      }
    };
    loadModels();
  }, []);

  // Load chat list from DB on mount
  useEffect(() => {
    const loadChatList = async () => {
      try {
        const list = await invoke("load_chatlist", { sessionToken });
        setChatList(list || []);
      } catch {
        // DB might not be ready yet, silently ignore
      }
    };
    loadChatList();
  }, [sessionToken]);

  // Load messages when a chat is opened from sidebar
  const openChat = useCallback(async (id) => {
    if (isStreaming || loadingChat) return;
    if (id.startsWith("pending_")) {
      setActiveChatId(id);
      setActiveMessages([]);
      setChatActivity({ chatId: id, tool_calls: [], research_queries: [] });
      return;
    }

    setActiveChatId(id);
    setLoadingChat(true);
    setActiveMessages([]);
    setChatActivity({ chatId: id, tool_calls: [], research_queries: [] });
    try {
      const [chat, activity] = await Promise.all([
        invoke("load_chat_memory", { id, sessionToken }),
        invoke("load_chat_activity", { id, sessionToken }).catch(() => ({ tool_calls: [], research_queries: [] })),
      ]);
      const msgs = (chat.messages || []).map((m, i) => ({
        id: i,
        role: m.role === "assistant" ? "bot" : m.role,
        text: m.content,
        turnId: m.turn_id || null,
      }));
      setActiveMessages(msgs);
      setChatActivity({ chatId: id, tool_calls: activity?.tool_calls || [], research_queries: activity?.research_queries || [] });
    } catch (err) {
      const errMsg = typeof err === "string" ? err : err?.message || "Unknown error";
      addToast("Failed to load chat: " + errMsg, "error");
      setActiveMessages([]);
      setChatActivity({ chatId: null, tool_calls: [], research_queries: [] });
      setActiveChatId(null);
    } finally {
      setLoadingChat(false);
    }
  }, [addToast, isStreaming, loadingChat, sessionToken]);

  const getModelId = useCallback((model) => {
    if (model.cloud) return OPENROUTER_ID_MAP[model.name] || model.name;
    return model.name;
  }, []);

  // Start a new chat — add a temporary entry to sidebar, clear messages
  const startNewChat = useCallback(() => {
    if (isStreaming || loadingChat) return;
    const tempId = "pending_" + Date.now();
    setActiveChatId(tempId);
    setActiveMessages([]);
    setChatActivity({ chatId: tempId, tool_calls: [], research_queries: [] });
    setChatList((prev) => [
      { id: tempId, title: "New chat" },
      ...prev,
    ]);
  }, [isStreaming, loadingChat]);

  // Reconcile with the DB, keeping any in-flight "pending_" entries the user just created.
  const refreshChatList = useCallback(async () => {
    try {
      const list = await invoke("load_chatlist", { sessionToken });
      setChatList((prev) => {
        const pending = prev.filter((c) => c.id.startsWith("pending_"));
        return [...pending, ...(list || [])];
      });
    } catch { /* ignore */ }
  }, [sessionToken]);

  const refreshChatActivity = useCallback(async (id) => {
    if (!id || id.startsWith("pending_")) return;
    try {
      const activity = await invoke("load_chat_activity", { id, sessionToken });
      setChatActivity((current) => current.chatId === id
        ? { chatId: id, tool_calls: activity?.tool_calls || [], research_queries: activity?.research_queries || [] }
        : current);
    } catch { /* activity is secondary UI; chat content remains usable */ }
  }, [sessionToken]);

  // Stop the running generation: unlock the UI immediately and tell the backend to cancel
  // its active model stream. Whatever partial text arrived stays in the bubble and is persisted.
  const stopGeneration = useCallback(() => {
    if (!isStreaming) return;
    turnSeqRef.current += 1; // invalidate the abandoned turn's callbacks
    stoppedRef.current = true;
    setIsStreaming(false);
    const botId = activeBotIdRef.current;
    if (botId != null) {
      setActiveMessages((prev) =>
        prev.map((m) =>
          m.id === botId && !m.text ? { ...m, text: STOPPED_TEXT } : m
        )
      );
    }
    invoke("stop_generation").catch(() => {});
  }, [isStreaming]);

  // Rename a conversation. Optimistic locally; persisted for real chats only.
  const renameChat = useCallback(async (id, title) => {
    const clean = (title || "").trim();
    if (!clean) return;
    setChatList((prev) => prev.map((c) => (c.id === id ? { ...c, title: clean } : c)));
    if (id.startsWith("pending_")) return;
    try {
      await invoke("rename_chat", { id, title: clean, sessionToken });
    } catch {
      addToast("Failed to rename chat", "error");
    }
  }, [addToast, sessionToken]);

  // Delete a conversation permanently (backend also drops its scoped memories).
  const deleteChat = useCallback(async (id) => {
    if (id.startsWith("pending_")) {
      setChatList((prev) => prev.filter((c) => c.id !== id));
      if (activeChatId === id) {
        setActiveChatId(null);
        setActiveMessages([]);
        setChatActivity({ chatId: null, tool_calls: [], research_queries: [] });
      }
      return;
    }
    // The chat that is currently generating gets written by the backend when the turn
    // finishes — deleting it mid-stream would resurrect it as a zombie row.
    if (id === activeChatId && isStreaming) {
      addToast("Stop the current response before deleting this chat.", "info");
      return;
    }
    try {
      await invoke("delete_chat", { id, sessionToken });
      setChatList((prev) => prev.filter((c) => c.id !== id));
      if (activeChatId === id) {
        setActiveChatId(null);
        setActiveMessages([]);
        setChatActivity({ chatId: null, tool_calls: [], research_queries: [] });
      }
    } catch {
      addToast("Failed to delete chat", "error");
    }
  }, [activeChatId, isStreaming, addToast, sessionToken]);

  // Send a message
  const send = useCallback(async (text, setInput) => {
    const trimmed = text.trim();
    if (!trimmed || isStreaming || !selectedModel) return;

    if (typeof setInput === "function") setInput("");
    setIsStreaming(true);
    stoppedRef.current = false;
    const turnId = ++turnSeqRef.current;

    const responseId = (typeof crypto !== "undefined" && crypto.randomUUID)
      ? crypto.randomUUID()
      : `turn-${Date.now()}-${Math.random().toString(36).slice(2, 10)}`;
    const userMsg = { id: Date.now(), role: "user", text };
    const botMsg = { id: Date.now() + 1, role: "bot", text: "", model: selectedModel.name, turnId: responseId };
    activeBotIdRef.current = botMsg.id;

    setActiveMessages((prev) => [...prev, userMsg, botMsg]);

    const isPending = activeChatId && activeChatId.startsWith("pending_");
    let resolvedChatId = isPending ? null : activeChatId;

    const channel = new Channel();
    channel.onmessage = (token) => {
      // A stopped/abandoned turn must not keep painting into the bubble.
      if (turnSeqRef.current !== turnId || stoppedRef.current) return;
      setActiveMessages((prev) =>
        prev.map((m) =>
          m.id === botMsg.id ? { ...m, text: m.text + token } : m
        )
      );
    };

    try {
      const modelId = getModelId(selectedModel);
      const modelDetails = [modelId, selectedModel.provider];

      if (!isPending && activeChatId) {
        // Continue existing conversation from DB
        await invoke("continue_conversation", {
          id: activeChatId,
          message: trimmed,
          turnId: responseId,
          onEvent: channel,
          think: thinking,
          runtimeSettings,
          modelDetails,
          sessionToken,
        });
      } else {
        // New chat — backend saves to DB and returns (chatId, fullResponse)
        const result = await invoke("new_chat", {
          message: trimmed,
          turnId: responseId,
          onEvent: channel,
          think: thinking,
          runtimeSettings,
          modelDetails,
          sessionToken,
        });
        if (result && result[0]) {
          const realId = result[0];
          resolvedChatId = realId;
          const owningId = activeChatId;
          if (turnSeqRef.current === turnId) {
            setActiveChatId(realId);
            setChatActivity({ chatId: realId, tool_calls: [], research_queries: [] });
          } else {
            // Turn was stopped but the chat was still created server-side: adopt the real
            // id only if the user is still looking at this exact pending conversation.
            setActiveChatId((cur) => (cur === owningId ? realId : cur));
            setChatActivity((cur) => cur.chatId === owningId
              ? { chatId: realId, tool_calls: [], research_queries: [] }
              : cur);
          }
          setChatList((prev) => {
            const cleaned = prev.filter(
              (c) => !c.id.startsWith("pending_") || c.id !== owningId
            );
            return cleaned.some((c) => c.id === realId)
              ? cleaned
              : [{ id: realId, title: trimmed.slice(0, 60) }, ...cleaned];
          });
        }
      }
      if (!isPending) resolvedChatId = activeChatId;
      if (resolvedChatId && turnSeqRef.current === turnId) {
        await refreshChatActivity(resolvedChatId);
      }
      refreshChatList();
    } catch (err) {
      // The turn was stopped or superseded: its outcome no longer matters to the UI.
      if (turnSeqRef.current !== turnId || stoppedRef.current) return;

      let errMsg = typeof err === "string" ? err : err?.message || "Unknown error";

      if (errMsg.includes("transformCallback")) {
        errMsg = 'Not running in Tauri. Use "npm run tauri dev" instead of "npm run dev".';
      } else if (errMsg.toLowerCase().includes("not found") || errMsg.toLowerCase().includes("no chat")) {
        errMsg += "\n\nThe chat may have been deleted. Starting a fresh conversation.";
        setActiveChatId(null);
      } else if (errMsg.toLowerCase().includes("connection") || errMsg.toLowerCase().includes("timeout")) {
        errMsg = "Could not reach the model. Make sure Ollama is running and the model is pulled.";
      }

      setActiveMessages((prev) =>
        prev.map((m) =>
          m.id === botMsg.id
            ? { ...m, text: m.text ? `${m.text}\n\nError: ${errMsg}` : `Error: ${errMsg}` }
            : m
        )
      );
    } finally {
      // Skipped when the turn was stopped: stopGeneration already finalized the UI.
      if (turnSeqRef.current === turnId) {
        setIsStreaming(false);
        setActiveMessages((prev) =>
          prev.map((m) =>
            m.id === botMsg.id && !m.text
              ? { ...m, text: "No response received." }
              : m
          )
        );
      }
    }
  }, [isStreaming, selectedModel, activeChatId, thinking, runtimeSettings, getModelId, refreshChatList, refreshChatActivity, sessionToken]);

  return {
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
    refreshChatList,
  };
}
