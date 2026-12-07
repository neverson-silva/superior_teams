import { useLocale } from "../../i18n/LocaleProvider";
import { useEffect, useRef, useState, type ReactNode } from "react";
import {
  ArrowDownloadRegular,
  ArrowRightRegular,
  CalendarAddRegular,
  CheckmarkRegular,
  CopyRegular,
  DeleteRegular,
  LockClosedRegular,
  OpenRegular,
  PrintRegular,
  SendRegular,
  ShapesRegular,
  TagRegular,
} from "@fluentui/react-icons";
import type { CalendarEvent } from "./calendar";

import { readAppError } from "../../lib/app-error";

export type CalendarEventContextMenuProps = {
  event: CalendarEvent;
  x: number;
  y: number;
  categories: { name: string; color: string }[];
  categoriesLoading: boolean;
  onClose: () => void;
  onPrint: () => void;
  onOpen: () => void;
  onJoin: () => void;
  onForward: (recipients: string[], comment: string) => Promise<void>;
  onShowAs: (value: string) => Promise<void>;
  onCategorize: (names: string[]) => Promise<void>;
  onPrivate: (value: boolean) => Promise<void>;
  onDuplicate: () => Promise<void>;
  onSaveIcs: () => void;
  onDelete: (eventId: string) => void;
};

export function CalendarEventContextMenu({ event, x, y, categories, categoriesLoading, onClose, onPrint, onOpen, onJoin, onForward, onShowAs, onCategorize, onPrivate, onDuplicate, onSaveIcs, onDelete }: CalendarEventContextMenuProps) {
  const { t } = useLocale();

  const ref = useRef<HTMLElement>(null);
  const [submenu, setSubmenu] = useState<string | null>(null);
  const [pending, setPending] = useState(false);
  const [issue, setIssue] = useState("");
  const [forwardOpen, setForwardOpen] = useState(false);
  const [recipients, setRecipients] = useState("");
  const [comment, setComment] = useState("");
  const [menuSize, setMenuSize] = useState({ width: 258, height: 440 });

  useEffect(() => {
    const node = ref.current;
    if (node) setMenuSize({ width: node.offsetWidth, height: node.offsetHeight });
    node?.querySelector<HTMLButtonElement>("button")?.focus();
    const close = (event: KeyboardEvent) => { if (event.key === "Escape") { event.stopPropagation(); onClose(); } };
    const outside = (event: PointerEvent) => { if (event.target instanceof Node && !ref.current?.contains(event.target)) onClose(); };
    window.addEventListener("keydown", close, true);
    document.addEventListener("pointerdown", outside, true);
    return () => { window.removeEventListener("keydown", close, true); document.removeEventListener("pointerdown", outside, true); };
  }, [onClose]);

  const left = Math.max(8, Math.min(x, window.innerWidth - menuSize.width - 8));
  const top = Math.max(8, Math.min(y, window.innerHeight - menuSize.height - 8));
  const submenuSide = left + menuSize.width + 230 < window.innerWidth ? "left-full ml-1" : "right-full mr-1";
  const row = "flex min-h-10 w-full items-center gap-3 rounded-sm px-3 text-left text-[13px] text-app-text transition-colors duration-100 hover:bg-surface-3 focus-visible:bg-surface-3 focus-visible:outline-none disabled:cursor-wait disabled:opacity-50";
  const act = async (action: () => void | Promise<void>) => {
    if (pending) return;
    setPending(true); setIssue("");
    try { await action(); onClose(); }
    catch (error) { setIssue(readAppError(error, t("calendar-menu.actionError")).message); }
    finally { setPending(false); }
  };
  const submenuButton = (id: string, label: string, icon: ReactNode, tint = "text-muted") => <button type="button" disabled={pending} className={row} aria-haspopup="menu" aria-expanded={submenu === id} onMouseEnter={() => setSubmenu(id)} onFocus={() => setSubmenu(id)} onClick={() => setSubmenu(submenu === id ? null : id)}><span className={tint}>{icon}</span><span className="flex-1">{label}</span><ArrowRightRegular fontSize={16} className="text-muted" /></button>;
  const action = (label: string, icon: ReactNode, fn: () => void | Promise<void>, tint = "text-muted", selected = false) => <button type="button" role="menuitemradio" aria-checked={selected} disabled={pending} className={row} onClick={() => void act(fn)}><span className={tint}>{icon}</span><span className="flex-1">{label}</span>{selected && <CheckmarkRegular fontSize={15} className="text-brand-bright" />}</button>;

  return <div className="fixed inset-0 z-[120]" role="presentation" onContextMenu={(e) => { e.preventDefault(); onClose(); }}>
    <section ref={ref} role="menu" aria-label={t("calendar-menu.options", { title: event.title })} className="absolute w-[min(258px,calc(100vw-16px))] overflow-visible rounded-md border border-line bg-chat-menu-background p-1 shadow-xl animate-profile-menu-enter motion-reduce:animate-none" style={{ top, left }} onMouseLeave={() => setSubmenu(null)}>
      <button type="button" role="menuitem" className={row} onClick={() => { onPrint(); onClose(); }}><PrintRegular fontSize={19} className="text-muted" />{t("calendar-menu.print")}</button>
      <Divider />
      <div className="relative">{submenuButton("open", t("calendar-menu.open"), <OpenRegular fontSize={19} />)}
        {submenu === "open" && <Submenu side={submenuSide}>{action(t("calendar-menu.details"), <OpenRegular fontSize={17} />, onOpen)}{event.joinUrl && action(t("calendar-menu.join"), <CalendarAddRegular fontSize={17} />, onJoin, "text-brand-bright")}</Submenu>}
      </div>
      <div className="relative">{submenuButton("forward", t("calendar-menu.forward"), <SendRegular fontSize={19} />, "text-brand-bright")}
        {submenu === "forward" && <Submenu side={submenuSide}><button type="button" role="menuitem" className={row} onClick={() => { setForwardOpen(true); setSubmenu(null); }}><SendRegular fontSize={17} className="text-brand-bright" />{t("calendar-menu.email")}</button></Submenu>}
      </div>
      <div className="relative">{submenuButton("showAs", t("calendar-menu.showAs"), <ShapesRegular fontSize={19} />)}
      {submenu === "showAs" && <Submenu side={submenuSide}>{([["free",t("calendar-menu.free")],["workingElsewhere",t("calendar-menu.elsewhere")],["tentative",t("calendar-menu.tentative")],["busy",t("calendar-menu.busy")],["oof",t("calendar-menu.oof")]] as const).map(([value,label])=>action(label,<ShapesRegular fontSize={16}/>,()=>onShowAs(value),"text-muted",event.showAs===value))}</Submenu>}
      </div>
      <div className="relative">{submenuButton("categories", t("calendar-menu.categorize"), <TagRegular fontSize={19} />, "text-brand-bright")}
      {submenu === "categories" && <Submenu side={submenuSide}>{categoriesLoading ? <p className="px-3 py-2 text-xs text-muted">{t("calendar-menu.loading")}</p> : categories.length ? categories.map((category) => {
        const enabled = event.categories.some((name) => name.toLocaleLowerCase() === category.name.toLocaleLowerCase());
        return action(category.name, <CategoryDot color={category.color} />, () => onCategorize(enabled ? event.categories.filter((name) => name !== category.name) : [...event.categories, category.name]), "text-muted", enabled);
      }) : <p className="px-3 py-2 text-xs text-muted">{t("calendar-menu.noCategories")}</p>}{event.categories.length > 0 && <><Divider />{action(t("calendar-menu.clearCategories"), <TagRegular fontSize={16}/>, () => onCategorize([]))}</>}</Submenu>}</div>
      <button type="button" role="menuitemcheckbox" aria-checked={event.sensitivity === "private"} disabled={pending} className={row} onClick={() => void act(() => onPrivate(event.sensitivity !== "private"))}><LockClosedRegular fontSize={19} className="text-warning" /><span className="flex-1">{t("calendar-menu.private")}</span>{event.sensitivity === "private" && <CheckmarkRegular fontSize={15} className="text-brand-bright" />}</button>
      <Divider />
      <button type="button" role="menuitem" disabled={pending} className={row} onClick={() => void act(onDuplicate)}><CopyRegular fontSize={19} className="text-muted" />{t("calendar-menu.duplicate")}</button>
      <button type="button" role="menuitem" className={row} onClick={onSaveIcs}><ArrowDownloadRegular fontSize={19} className="text-muted" />{t("calendar-menu.saveIcs")}</button>
      {event.isRecurring ? <div className="relative">{submenuButton("delete", t("calendar-menu.delete"), <DeleteRegular fontSize={19} />, "text-danger")}{submenu === "delete" && <Submenu side={submenuSide}>{action(t("calendar-menu.deleteOccurrence"), <DeleteRegular fontSize={17} />, () => onDelete(event.id), "text-danger")}{event.seriesMasterId && action(t("calendar-menu.deleteSeries"), <DeleteRegular fontSize={17} />, () => onDelete(event.seriesMasterId!), "text-danger")}</Submenu>}</div> : <button type="button" role="menuitem" className={row} onClick={() => { onDelete(event.id); onClose(); }}><DeleteRegular fontSize={19} className="text-danger" /><span className="flex-1">{t("calendar-menu.delete")}</span></button>}
      {issue && <p className="m-1 rounded bg-danger-subtle px-2 py-1 text-xs text-danger" role="alert">{issue}</p>}
    </section>
    {forwardOpen && <div className="fixed inset-0 z-[121] grid place-items-center bg-overlay-modal p-4" onMouseDown={(e)=>{if(e.target===e.currentTarget)setForwardOpen(false)}}>
      <form className="w-full max-w-md rounded-lg border border-line bg-surface-1 p-4 text-app-text shadow-2xl" onSubmit={(e)=>{e.preventDefault(); void act(async()=>{const parsed=recipients.split(/[;,\n]+/).map(v=>v.trim()).filter(Boolean); await onForward(parsed,comment); setForwardOpen(false);});}}>
        <h2 className="m-0 text-base font-semibold">{t("calendar-menu.forwardInvite")}</h2><p className="mt-1 text-xs text-muted">{event.title}</p>
        <label className="mt-3 block text-xs text-muted">{t("calendar-menu.recipients")}<input autoFocus required value={recipients} onChange={(e)=>setRecipients(e.target.value)} placeholder={t("calendar-menu.emailPlaceholder")} className="mt-1 h-9 w-full rounded border border-line bg-surface-2 px-2 text-sm text-app-text" /></label>
        <label className="mt-3 block text-xs text-muted">{t("calendar-menu.optionalMessage")}<textarea value={comment} onChange={(e)=>setComment(e.target.value)} maxLength={2000} className="mt-1 min-h-20 w-full rounded border border-line bg-surface-2 p-2 text-sm text-app-text" /></label>
        {issue && <p role="alert" className="text-xs text-danger">{issue}</p>}
        <footer className="mt-4 flex justify-end gap-2"><button type="button" className="rounded-md px-3 py-2 text-sm text-muted hover:bg-surface-2" onClick={()=>setForwardOpen(false)}>{t("calendar-menu.cancel")}</button><button type="submit" disabled={pending} className="rounded-md bg-brand px-3 py-2 text-sm font-medium text-text-on-accent disabled:opacity-60">{pending ? t("calendar-menu.forwarding") : t("calendar-menu.send")}</button></footer>
      </form>
    </div>}
  </div>;
}

function Divider(){return <div className="my-1 border-t border-line" aria-hidden="true"/>;}
function Submenu({children,side}:{children:ReactNode;side:string}){return <div role="menu" className={`absolute ${side} top-0 z-10 max-h-[calc(100dvh-16px)] min-w-52 overflow-y-auto rounded-md border border-line bg-chat-menu-background p-1 shadow-xl`}>{children}</div>;}
function CategoryDot({color}:{color:string}){const className:Record<string,string>={red:"bg-danger",orange:"bg-warning",yellow:"bg-warning",green:"bg-good",blue:"bg-brand-bright",purple:"bg-brand",preset0:"bg-danger",preset1:"bg-warning",preset3:"bg-warning",preset4:"bg-good",preset7:"bg-brand-bright",preset8:"bg-brand"};return <span aria-hidden="true" className={`size-3 rounded-full ${className[color.toLowerCase()]??"bg-muted"}`}/>;}
