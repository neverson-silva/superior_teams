import { useEffect, type PointerEvent } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  AlertCircle,
  ArrowRight,
  CalendarDays,
  LoaderCircle,
  MessageSquareText,
  Video,
  X,
} from "lucide-react";
import { TeamsBrandMark } from "../../components/TeamsBrandMark";
import { useAuthStore } from "../../stores/auth.store";
import "./AuthScreen.css";

const welcomeCards = [
  {
    icon: MessageSquareText,
    tone: "violet",
    title: "Conversas à mão",
    description: "Encontre suas conversas e veja quem está disponível para falar.",
    footer: "Chat",
    detail: "Mensagens e contatos",
  },
  {
    icon: Video,
    tone: "blue",
    title: "Reuniões sem complicação",
    description: "Confira a câmera e o microfone antes de entrar na reunião.",
    footer: "Reuniões",
    detail: "Áudio e vídeo",
  },
  {
    icon: CalendarDays,
    tone: "green",
    title: "Sua agenda num só lugar",
    description: "Veja seus compromissos do dia, da semana ou do mês.",
    footer: "Calendário",
    detail: "Dia, semana e mês",
  },
];

export function AuthScreen() {
  const canSignIn = useAuthStore((state) => state.canSignIn);
  const signingIn = useAuthStore((state) => state.signingIn);
  const issue = useAuthStore((state) => state.issue);
  const initialize = useAuthStore((state) => state.initialize);
  const startSignIn = useAuthStore((state) => state.startSignIn);

  useEffect(() => { void initialize(); }, [initialize]);

  const moveWindow = (event: PointerEvent<HTMLElement>) => {
    if (event.button !== 0 || !isTauri()) return;
    if (event.target instanceof Element && event.target.closest("button, a, input, [role='button']")) return;
    void getCurrentWindow().startDragging().catch(() => {});
  };
  const closeWindow = () => {
    if (isTauri()) void getCurrentWindow().close().catch(() => {});
  };

  return (
    <main className="auth-welcome">
      <section className="auth-welcome__frame" aria-labelledby="auth-welcome-title">
        <header className="auth-welcome__titlebar" onPointerDown={moveWindow}>
          <div className="auth-welcome__brand">
            <TeamsBrandMark className="auth-welcome__brand-mark" />
            <span>Superior Teams · Microsoft 365</span>
          </div>
          <button className="auth-welcome__close" type="button" aria-label="Fechar janela" title="Fechar" onClick={closeWindow}>
            <X size={16} aria-hidden="true" />
          </button>
        </header>

        <div className="auth-welcome__content">
          <div className="auth-welcome__intro">
            <div className="auth-welcome__intro-copy">
              <div className="auth-welcome__eyebrow">
                <span className="auth-welcome__pulse" aria-hidden="true" />
                ULTRARRÁPIDO · ULTRALEVE
              </div>
              <h1 id="auth-welcome-title">Bem-vindo ao <span>Superior Teams</span></h1>
              <p>Um app que usa pouca memória para você conversar, participar de reuniões e acompanhar sua agenda.</p>
            </div>
            {canSignIn && (
              <div className="auth-welcome__status">
                <span className="auth-welcome__status-dot" aria-hidden="true" />
                <span>Pronto para conectar</span>
              </div>
            )}
          </div>

          <div className="auth-welcome__cards" aria-label="Recursos do Superior Teams">
            {welcomeCards.map(({ icon: Icon, tone, title, description, footer, detail }) => (
              <article className={`auth-welcome__card auth-welcome__card--${tone}`} key={title}>
                <div className="auth-welcome__card-icon"><Icon size={19} strokeWidth={1.8} aria-hidden="true" /></div>
                <h2>{title}</h2>
                <p>{description}</p>
                <div className="auth-welcome__card-meta">
                  <span>{footer}</span>
                  <span>{detail}</span>
                </div>
              </article>
            ))}
          </div>

          {issue && (
            <div className="auth-welcome__issue" role="alert">
              <AlertCircle size={14} aria-hidden="true" />
              <span>{issue.message}</span>
            </div>
          )}

          <footer className="auth-welcome__footer">
            <button
              className="auth-welcome__primary"
              type="button"
              onClick={() => void startSignIn()}
              disabled={!canSignIn || signingIn}
            >
              {signingIn && <LoaderCircle className="auth-welcome__spinner" size={16} aria-hidden="true" />}
              <span>{signingIn ? "Aguardando a Microsoft…" : "Entrar"}</span>
              {!signingIn && <ArrowRight size={15} aria-hidden="true" />}
            </button>
          </footer>
        </div>
      </section>
    </main>
  );
}
