import { useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type RefObject } from "react";
import { createPortal } from "react-dom";
import {
  Building2, Search, Smile, SmilePlus, X,
} from "lucide-react";
import { channelMediaId, messageMediaUrl, subscribeToMessageMedia } from "../lib/message-media";

export type ReactionPerson = { id: string; displayName: string | null; reactedAt: string | null };
export type MessageReactionSummary = { reactionType: string; count: number; isMine: boolean; customContentId?: string | null; displayName?: string | null; people: ReactionPerson[] };

export const REACTION_OPTIONS = [
  { type: "👍", label: "Curtir" }, { type: "❤️", label: "Amor" }, { type: "😂", label: "Rir" },
  { type: "😮", label: "Surpresa" }, { type: "😢", label: "Triste" }, { type: "😠", label: "Bravo" },
];

type TeamsEmojiAsset = { id: string; version: string };
const TEAMS_EMOTICON_ASSETS: Record<string, TeamsEmojiAsset> = {
  "👍": { id: "yes", version: "v70" },
  "❤️": { id: "heart", version: "v34" },
  "😂": { id: "cwl", version: "v17" },
  "😮": { id: "surprised", version: "v17" },
  "😢": { id: "cry", version: "v18" },
  "😠": { id: "angry", version: "v39" },
};
const TEAMS_EMOTICON_CDN = "https://statics.teams.cdn.office.net/evergreen-assets/personal-expressions/v2/assets/emoticons";

export function reactionEmoji(type: string) {
  const known: Record<string, string> = { like: "👍", heart: "❤️", laugh: "😂", surprised: "😮", sad: "😢", angry: "😠" };
  return known[type] ?? type;
}

function reactionGroupKey(type: string) {
  // Keep the provider's exact type for writes, but present all tones as one 👍 group.
  return reactionEmoji(type).replace(/[🏻🏼🏽🏾🏿]/gu, "");
}

function TeamsReactionEmoji({ glyph, className = "size-5", asset: providedAsset }: { glyph: string; className?: string; asset?: TeamsEmojiAsset }) {
  const asset = providedAsset ?? TEAMS_EMOTICON_ASSETS[glyph];
  const [failed, setFailed] = useState(false);
  const source = asset && `${TEAMS_EMOTICON_CDN}/${asset.id}/default/100_f.png`;
  return <span className={`relative inline-flex shrink-0 items-center justify-center overflow-hidden ${className}`} aria-hidden="true">
    {source && !failed
      ? <img src={source} alt="" loading="lazy" decoding="async" draggable={false} className="size-full object-contain" onError={() => setFailed(true)} />
      : <span className="font-chat leading-none">{glyph}</span>}
  </span>;
}

export function MessageReactionGlyph({ type, className = "size-5" }: { type: string; className?: string }) {
  return <TeamsReactionEmoji glyph={reactionEmoji(type)} className={className} />;
}

type EmojiEntry = { glyph: string; label: string; teamsAsset?: TeamsEmojiAsset };
type EmojiCategory = { id: string; label: string; icon: typeof Smile; items: EmojiEntry[] };

const RECENT_STORAGE_KEY = "superior-teams:reaction-picker:recent-v1";
const DEFAULT_RECENTS: EmojiEntry[] = REACTION_OPTIONS.map(({ type, label }) => ({ glyph: type, label }));

function getRecentEmojis(): string[] {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(RECENT_STORAGE_KEY) || "[]");
    return Array.isArray(value) ? value.filter((item): item is string => typeof item === "string").slice(0, 48) : [];
  }
  catch { return []; }
}

function rememberEmoji(glyph: string) {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(RECENT_STORAGE_KEY) || "[]");
    const previous = Array.isArray(value) ? value.filter((item): item is string => typeof item === "string") : [];
    const recent = [glyph, ...previous.filter((item) => item !== glyph)].slice(0, 48);
    localStorage.setItem(RECENT_STORAGE_KEY, JSON.stringify(recent));
  } catch { /* Recent emoji remain usable if browser storage is unavailable. */ }
}

type PickerPlacement = "above" | "below";

type PickerBounds = { top: number; right: number; bottom: number; left: number };

function getPickerBounds(anchor: HTMLElement): PickerBounds {
  const conversation = document.getElementById("conversation-pane");
  let parent = anchor.parentElement;
  let scrollBoundary: HTMLElement | null = null;
  while (parent && parent !== document.body) {
    const overflowY = window.getComputedStyle(parent).overflowY;
    if (overflowY === "auto" || overflowY === "scroll" || overflowY === "overlay") {
      scrollBoundary = parent;
      break;
    }
    parent = parent.parentElement;
  }
  const conversationRect = conversation?.getBoundingClientRect();
  const scrollRect = scrollBoundary?.getBoundingClientRect();
  const viewport = { top: 0, right: window.innerWidth, bottom: window.innerHeight, left: 0 };
  const rects = [viewport, conversationRect, scrollRect].filter((rect): rect is DOMRect => Boolean(rect));
  return {
    top: Math.max(...rects.map((rect) => rect.top)),
    right: Math.min(...rects.map((rect) => rect.right)),
    bottom: Math.min(...rects.map((rect) => rect.bottom)),
    left: Math.max(...rects.map((rect) => rect.left)),
  };
}

function ReactionPickerPanel({ onSelect, anchorRef, panelElementRef }: { onSelect: (emoji: EmojiEntry) => void; anchorRef: RefObject<HTMLButtonElement | null>; panelElementRef: RefObject<HTMLDivElement | null> }) {
  const [category, setCategory] = useState("recent");
  const [query, setQuery] = useState("");
  const [placement, setPlacement] = useState<PickerPlacement>("above");
  const [position, setPosition] = useState<{ top: number; left: number; width: number; height: number } | null>(null);
  const [catalog, setCatalog] = useState<EmojiCategory[]>([]);
  const [tabs, setTabs] = useState<{ id: string; label: string; icon: typeof Smile }[]>([{ id: "recent", label: "Recentes", icon: Smile }]);
  const [recent] = useState<string[]>(() => getRecentEmojis());
  useEffect(() => {
    let active = true;
    void import("./reaction-emoji-catalog").then(({ categories: loadedCategories, categoryTabs, teamsEmojiAsset }) => {
      if (active) {
        setCatalog(loadedCategories.map((group) => ({ ...group, items: group.items.map((item) => ({ ...item, teamsAsset: teamsEmojiAsset(item.glyph) })) })));
        setTabs(categoryTabs);
      }
    });
    return () => { active = false; };
  }, []);
  useLayoutEffect(() => {
    const anchor = anchorRef.current;
    const panel = panelElementRef.current;
    if (!anchor || !panel) return;
    const updatePlacement = () => {
      const anchorRect = anchor.getBoundingClientRect();
      const bounds = getPickerBounds(anchor);
      const availableAbove = Math.max(0, anchorRect.top - bounds.top - 8);
      const availableBelow = Math.max(0, bounds.bottom - anchorRect.bottom - 8);
      const width = Math.max(0, Math.min(344, bounds.right - bounds.left - 16));
      const desiredHeight = Math.min(360, Math.max(0, bounds.bottom - bounds.top - 16));
      const nextPlacement: PickerPlacement = availableAbove >= desiredHeight || availableAbove >= availableBelow
        ? "above"
        : "below";
      const available = nextPlacement === "above" ? availableAbove : availableBelow;
      const height = Math.min(desiredHeight, available);
      const unclampedTop = nextPlacement === "above" ? anchorRect.top - height - 8 : anchorRect.bottom + 8;
      const top = Math.max(bounds.top + 8, Math.min(unclampedTop, bounds.bottom - height - 8));
      const left = Math.max(bounds.left + 8, Math.min(anchorRect.right - width, bounds.right - width - 8));
      setPlacement((current) => current === nextPlacement ? current : nextPlacement);
      setPosition((current) => current?.top === top && current.left === left && current.width === width && current.height === height
        ? current
        : { top, left, width, height });
    };
    updatePlacement();
    document.addEventListener("scroll", updatePlacement, { capture: true, passive: true });
    window.addEventListener("resize", updatePlacement, { passive: true });
    return () => {
      document.removeEventListener("scroll", updatePlacement, true);
      window.removeEventListener("resize", updatePlacement);
    };
  }, [anchorRef, panelElementRef]);
  const searchRef = useRef<HTMLInputElement>(null);
  const activeCategory = tabs.find((tab) => tab.id === category) ?? tabs[0];
  const allItems = useMemo(() => catalog.flatMap((group) => group.items), [catalog]);
  const matches = useMemo(() => {
    if (!query.trim()) return null;
    const needle = query.trim().toLocaleLowerCase();
    const seen = new Set<string>();
    return allItems.filter((item) => {
      if (seen.has(item.glyph)) return false;
      seen.add(item.glyph);
      return item.glyph.includes(needle) || item.label.toLocaleLowerCase().includes(needle);
    }).slice(0, 240);
  }, [allItems, query]);
  const recentItems = recent.map((glyph) => allItems.find((item) => item.glyph === glyph) ?? { glyph, label: glyph });
  const source = matches ?? (category === "recent" ? recentItems.length ? recentItems : DEFAULT_RECENTS.map((item) => ({ ...item, teamsAsset: allItems.find((entry) => entry.glyph === item.glyph)?.teamsAsset })) : catalog.find((item) => item.id === category)?.items ?? []);
  const uniqueItems = useMemo(() => {
    const seen = new Set<string>();
    return source.filter((item) => seen.has(item.glyph) ? false : (seen.add(item.glyph), true));
  }, [source]);

  const panelStyle: CSSProperties = position
    ? { position: "fixed", top: position.top, left: position.left, width: position.width, height: position.height }
    : { position: "fixed", top: 0, left: 0, width: 344, height: 360, visibility: "hidden" };
  return <div ref={panelElementRef} style={panelStyle} className="z-[10000] flex max-h-[calc(100dvh-16px)] flex-col overflow-hidden rounded-lg border border-line bg-surface-1 text-app-text shadow-panel" role="dialog" aria-label="Seletor de emojis" data-placement={placement}>
    <div className="flex shrink-0 items-center gap-2 border-b border-line px-3 py-2">
      <label className="flex h-8 min-w-0 flex-1 items-center gap-2 rounded-md border-b-2 border-brand-bright bg-surface-2 px-2 text-muted focus-within:text-app-text">
        <Search size={15} aria-hidden="true" />
        <input ref={searchRef} value={query} onChange={(event) => setQuery(event.target.value)} className="min-w-0 flex-1 border-0 bg-transparent text-[12px] text-app-text outline-none placeholder:text-muted" placeholder="Pesquisar emojis, GIFs ou adesivos" aria-label="Pesquisar emojis, GIFs ou adesivos" />
        {query && <button type="button" onClick={() => { setQuery(""); searchRef.current?.focus(); }} className="inline-flex size-5 items-center justify-center rounded text-muted hover:bg-surface-3 hover:text-app-text" aria-label="Limpar pesquisa"><X size={13} /></button>}
      </label>
    </div>
    <div className="flex min-h-0 flex-1 flex-col px-3 pt-2">
      <div className="mb-1 flex h-6 shrink-0 items-center justify-between text-[12px] font-medium text-app-text">
        <span>{matches ? "Resultados" : activeCategory.label}</span>
        {category === "organization" && <span className="text-[10px] font-normal text-muted">Não disponível nesta origem</span>}
      </div>
      {category === "organization" && !matches ? <div className="flex flex-1 flex-col items-center justify-center gap-2 px-6 text-center text-[11px] text-muted"><Building2 size={22} /><span>Os emojis personalizados da organização são fornecidos pela sessão do Teams e não estão disponíveis na API de reações atual.</span></div> : <div className="grid min-h-0 flex-1 auto-rows-[38px] grid-cols-7 content-start justify-items-center gap-0 overflow-y-auto overscroll-contain pb-2" role="listbox" aria-label={matches ? "Resultados de emoji" : activeCategory.label}>
        {uniqueItems.map((item, index) => <button key={`${item.glyph}-${index}`} type="button" role="option" aria-label={item.label} title={item.label} className="inline-flex size-9 items-center justify-center rounded-md transition-colors hover:bg-surface-3 focus-visible:outline-2 focus-visible:outline-brand-bright" onClick={() => onSelect(item)}><TeamsReactionEmoji glyph={item.glyph} asset={item.teamsAsset} className="size-7" /></button>)}
        {matches && uniqueItems.length === 0 && <p className="col-span-7 mt-5 text-center text-[11px] text-muted">Nenhum emoji encontrado</p>}
      </div>}
    </div>
    <nav className="flex h-9 shrink-0 items-center justify-between border-t border-line bg-surface-2 px-1" aria-label="Categorias de emoji">
      {tabs.map(({ id, label, icon: Icon }) => <button key={id} type="button" aria-label={label} title={label} aria-pressed={category === id && !query} onClick={() => { setCategory(id); setQuery(""); }} className={`inline-flex size-7 shrink-0 items-center justify-center rounded-md transition-colors ${category === id && !query ? "bg-surface-3 text-brand-bright" : "text-muted hover:bg-surface-3 hover:text-app-text"}`}><Icon size={15} strokeWidth={1.8} /></button>)}
    </nav>
  </div>;
}

export function MessageReactionPicker({ disabled, onReact, pill = false, toolbar = false }: { disabled: boolean; pendingReactionTypes?: string[]; onReact: (reactionType: string) => void; pill?: boolean; toolbar?: boolean }) {
  const [open, setOpen] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const panelRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const onPointerDown = (event: PointerEvent) => {
      const target = event.target as Node;
      if (!rootRef.current?.contains(target) && !panelRef.current?.contains(target)) setOpen(false);
    };
    const onKeyDown = (event: KeyboardEvent) => { if (event.key === "Escape") setOpen(false); };
    document.addEventListener("pointerdown", onPointerDown);
    document.addEventListener("keydown", onKeyDown);
    return () => { document.removeEventListener("pointerdown", onPointerDown); document.removeEventListener("keydown", onKeyDown); };
  }, [open]);
  const buttonSize = toolbar ? "h-7 w-7" : pill ? "h-6 w-6" : "h-7 w-7";
  return <div className="relative" ref={rootRef}>
    <button ref={triggerRef} className={`inline-flex ${buttonSize} cursor-pointer items-center justify-center text-muted transition-colors hover:bg-surface-3 hover:text-app-text disabled:cursor-not-allowed disabled:opacity-50 ${toolbar ? "rounded-md" : pill ? "rounded-full border border-line-soft bg-surface-2" : "rounded-md"}`} type="button" aria-label="Adicionar reação" aria-expanded={open} title="Adicionar reação" disabled={disabled} onClick={() => setOpen((current) => !current)}><SmilePlus size={toolbar ? 16 : pill ? 13 : 11} /></button>
    {open && createPortal(<ReactionPickerPanel anchorRef={triggerRef} panelElementRef={panelRef} onSelect={(emoji) => {
      rememberEmoji(emoji.glyph);
      setOpen(false);
      onReact(emoji.glyph);
    }} />, document.body)}
  </div>;
}

export function MessageReactionList({ reactions, disabled, pendingReactionTypes = [], onReact, onAdd, chatId, messageId, teamId, channelId, parentMessageId, className = "inline-flex w-fit" }: { reactions: MessageReactionSummary[]; disabled: boolean; pendingReactionTypes?: string[]; onReact: (reactionType: string, remove: boolean) => void; onAdd?: (reactionType: string) => void; chatId?: string; messageId?: string; teamId?: string; channelId?: string; parentMessageId?: string; className?: string }) {
  if (!reactions.length) return null;
  const groups = new Map<string, MessageReactionSummary[]>();
  for (const reaction of reactions) {
    const key = reactionGroupKey(reaction.reactionType);
    groups.set(key, [...(groups.get(key) ?? []), reaction]);
  }
  return <div className={`${className} max-w-full items-center gap-1`} aria-label="Reações da mensagem">
    {[...groups.entries()].map(([key, variants]) => {
      const reaction = variants[0];
      const ownReaction = variants.find((variant) => variant.isMine);
      const count = variants.reduce((sum, variant) => sum + variant.count, 0);
      const names = variants.flatMap((variant) => variant.people.map((person) => person.displayName || "Participante"));
      const title = `${ownReaction ? "Remover sua reação" : "Adicionar sua reação"}${names.length ? ` · ${names.join(", ")}` : ""}`;
      const custom = Boolean(reaction.customContentId);
      const label = reaction.displayName || "Emoji personalizado";
      const canLoadCustom = messageId && ((chatId && !teamId && !channelId) || (teamId && channelId));
      const pending = variants.some((variant) => pendingReactionTypes.includes(variant.reactionType));
      return <button className={`inline-flex h-6 min-w-8 shrink-0 cursor-pointer items-center justify-center gap-1 rounded-full border px-1.5 text-[10px] leading-none tabular-nums transition-colors disabled:cursor-not-allowed disabled:opacity-50 ${ownReaction ? "border-brand-bright bg-brand-wash text-app-text hover:bg-brand-wash" : "border-line-soft bg-surface-2 text-muted hover:border-muted hover:bg-surface-3"}`} key={key} type="button" aria-pressed={Boolean(ownReaction)} aria-label={`${label}, ${count}${ownReaction ? ", sua reação" : ""}`} title={pending ? `${title} (sincronizando)` : title} disabled={disabled || custom} onClick={() => ownReaction ? onReact(ownReaction.reactionType, true) : onAdd?.(key)}>{custom && canLoadCustom ? <HostedReactionEmoji chatId={chatId} messageId={messageId!} teamId={teamId} channelId={channelId} parentMessageId={parentMessageId} hostedId={reaction.customContentId!} alt={label} /> : custom ? <span className="font-chat">{reaction.displayName || ":emoji:"}</span> : <MessageReactionGlyph type={key} className="size-4" />}<span aria-hidden="true">{count}</span></button>;
    })}
    {onAdd && <MessageReactionPicker disabled={disabled} pendingReactionTypes={pendingReactionTypes} onReact={onAdd} pill />}
  </div>;
}

function HostedReactionEmoji({ chatId, messageId, hostedId, alt, teamId, channelId, parentMessageId }: { chatId?: string; messageId: string; hostedId: string; alt: string; teamId?: string; channelId?: string; parentMessageId?: string }) {
  const scope = chatId ?? (teamId && channelId ? channelMediaId(teamId, channelId, parentMessageId) : "");
  return <LocalReactionEmoji chatId={scope} messageId={messageId} hostedId={hostedId} alt={alt} />;
}

function LocalReactionEmoji({ chatId, messageId, hostedId, alt }: { chatId: string; messageId: string; hostedId: string; alt: string }) {
  const [attempt, setAttempt] = useState(0);
  const [failed, setFailed] = useState(false);
  useEffect(() => subscribeToMessageMedia(chatId, messageId, () => {
    setFailed(false);
    setAttempt((value) => value + 1);
  }), [chatId, messageId, hostedId]);
  const url = messageMediaUrl(chatId, messageId, { kind: "hosted", id: hostedId });
  const src = attempt && url ? `${url}?retry=${attempt}` : url;
  return <span className="inline-flex size-4 items-center justify-center" title={alt} aria-hidden="true">{src && !failed ? <img src={src} alt="" className="size-4 object-contain" onError={() => setFailed(true)} /> : <span className="max-w-12 truncate text-[8px]">{alt}</span>}</span>;
}
