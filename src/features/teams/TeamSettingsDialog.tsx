import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import { AlertCircle, LoaderCircle, Save, Settings2, X } from "lucide-react";
import { fetchTeamSettings, teamsIssue, updateTeamSettings, type Team, type TeamSettings } from "./teams";

const settingOptions: { key: keyof TeamSettings; label: string; detail: string }[] = [
  { key: "allowCreateUpdateChannels", label: "Criar e editar canais", detail: "Membros podem criar canais e alterar suas configurações." },
  { key: "allowCreatePrivateChannels", label: "Criar e editar canais privados", detail: "Membros podem criar e alterar canais privados." },
  { key: "allowDeleteChannels", label: "Excluir canais", detail: "Membros podem excluir canais da equipe." },
  { key: "allowUserEditMessages", label: "Editar mensagens próprias", detail: "Membros podem editar as mensagens que enviaram." },
  { key: "allowUserDeleteMessages", label: "Excluir mensagens próprias", detail: "Membros podem excluir as mensagens que enviaram." },
];

export function TeamSettingsDialog({ team, onClose }: { team: Team; onClose: () => void }) {
  const [settings, setSettings] = useState<TeamSettings | null>(null);
  const [issue, setIssue] = useState<string | null>(null);
  const [isLoading, setIsLoading] = useState(true);
  const [isSaving, setIsSaving] = useState(false);
  const [saved, setSaved] = useState(false);
  const closeRef = useRef<HTMLButtonElement>(null);
  const initialRef = useRef<TeamSettings | null>(null);

  useEffect(() => {
    let active = true;
    void fetchTeamSettings(team.id).then((value) => {
      if (!active) return;
      setSettings(value);
      initialRef.current = value;
      setIssue(null);
    }).catch((error: unknown) => {
      if (active) setIssue(teamsIssue(error, "Não foi possível carregar as configurações da equipe.").message);
    }).finally(() => {
      if (active) setIsLoading(false);
    });
    closeRef.current?.focus();
    return () => { active = false; };
  }, [team.id]);

  const hasChanges = settings !== null && initialRef.current !== null
    && settingOptions.some(({ key }) => settings[key] !== initialRef.current?.[key]);

  const handleSave = async () => {
    if (!settings || !hasChanges || isSaving) return;
    setIsSaving(true);
    setIssue(null);
    setSaved(false);
    try {
      await updateTeamSettings(team.id, settings);
      initialRef.current = settings;
      setSaved(true);
    } catch (error) {
      setIssue(teamsIssue(error, "Não foi possível salvar as configurações da equipe.").message);
    } finally {
      setIsSaving(false);
    }
  };

  const onDialogKeyDown = (event: KeyboardEvent<HTMLElement>) => {
    if (event.key === "Escape") {
      event.stopPropagation();
      onClose();
    }
  };

  return <div className="fixed inset-0 z-50 flex items-center justify-center bg-overlay-modal p-4" onMouseDown={(event) => {
    if (event.target === event.currentTarget) onClose();
  }}>
    <section className="flex max-h-[min(680px,86vh)] w-[min(520px,100%)] min-h-[280px] flex-col overflow-hidden rounded-xl border border-line bg-surface-1 shadow-panel" role="dialog" aria-modal="true" aria-labelledby="team-settings-title" onKeyDown={onDialogKeyDown}>
      <header className="flex shrink-0 items-center gap-3 border-b border-line px-4 py-3">
        <span className="grid size-9 shrink-0 place-items-center rounded-full bg-brand-wash text-brand-bright"><Settings2 size={17} /></span>
        <div className="min-w-0 flex-1">
          <h2 id="team-settings-title" className="m-0 truncate text-sm font-semibold text-app-text">Configurações da equipe</h2>
          <p className="m-0 truncate text-[11px] text-muted">{team.displayName}</p>
        </div>
        <button ref={closeRef} type="button" className="grid size-8 place-items-center rounded-md text-muted hover:bg-surface-2 hover:text-app-text" aria-label="Fechar configurações" onClick={onClose}><X size={16} /></button>
      </header>

      <div className="min-h-0 flex-1 overflow-auto px-4 py-3" aria-busy={isLoading || isSaving}>
        <p className="mb-3 mt-0 text-[11px] leading-4 text-muted">Estas opções alteram o que os membros podem fazer nos canais e nas mensagens desta equipe.</p>
        {isLoading ? <div className="flex min-h-32 items-center justify-center gap-2 text-xs text-muted" role="status"><LoaderCircle size={16} className="animate-spin text-brand-bright" />Carregando configurações…</div> : issue && !settings ? <div className="flex items-start gap-2 rounded-md border border-danger/35 bg-danger-subtle px-3 py-2.5 text-xs text-danger" role="alert"><AlertCircle size={15} className="mt-0.5 shrink-0" /><span>{issue}</span></div> : settings && <div className="grid gap-1">
          {settingOptions.map(({ key, label, detail }) => <label key={key} className="flex cursor-pointer items-start gap-3 rounded-md px-2 py-2.5 transition-colors hover:bg-surface-2">
            <input type="checkbox" className="mt-0.5 size-4 shrink-0 accent-brand-bright" checked={settings[key]} disabled={isSaving} onChange={(event) => {
              setSettings((current) => current ? { ...current, [key]: event.target.checked } : current);
              setSaved(false);
            }} />
            <span className="grid gap-0.5">
              <span className="text-xs font-medium text-app-text">{label}</span>
              <span className="text-[10px] leading-4 text-muted">{detail}</span>
            </span>
          </label>)}
        </div>}
        {issue && settings && <p className="mb-0 mt-2 text-[11px] text-danger" role="alert">{issue}</p>}
        {saved && <p className="mb-0 mt-2 text-[11px] text-good" role="status">Configurações salvas.</p>}
        {settings && <p className="mb-0 mt-3 text-[10px] leading-4 text-muted">A alteração exige consentimento administrativo do tenant.</p>}
      </div>

      <footer className="flex shrink-0 justify-end gap-2 border-t border-line px-4 py-3">
        <button type="button" className="min-h-9 rounded-md border border-line px-3 text-xs text-muted hover:bg-surface-2 disabled:opacity-60" onClick={onClose} disabled={isSaving}>Fechar</button>
        <button type="button" className="inline-flex min-h-9 items-center justify-center gap-2 rounded-md border border-brand bg-brand px-3 text-xs font-semibold text-text-on-accent hover:bg-brand-hover disabled:cursor-not-allowed disabled:opacity-50" onClick={() => void handleSave()} disabled={!settings || !hasChanges || isLoading || isSaving}>
          {isSaving ? <LoaderCircle size={13} className="animate-spin" /> : <Save size={13} />}{isSaving ? "Salvando…" : "Salvar alterações"}
        </button>
      </footer>
    </section>
  </div>;
}
