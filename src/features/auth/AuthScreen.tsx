import { useEffect } from "react";
import { AlertCircle, LoaderCircle, LockKeyhole, ShieldCheck } from "lucide-react";
import { useAuthStore } from "../../stores/auth.store";

export function AuthScreen() {
  const canSignIn = useAuthStore((state) => state.canSignIn);
  const signingIn = useAuthStore((state) => state.signingIn);
  const issue = useAuthStore((state) => state.issue);
  const initialize = useAuthStore((state) => state.initialize);
  const startSignIn = useAuthStore((state) => state.startSignIn);

  useEffect(() => { void initialize(); }, [initialize]);

  return (
    <main className="relative grid h-full min-h-0 w-full place-items-center overflow-hidden bg-app-bg px-5 py-6">
      <div className="pointer-events-none absolute -left-24 -top-28 size-72 rounded-full bg-brand-wash opacity-55" aria-hidden="true" />
      <div className="pointer-events-none absolute -bottom-40 -right-28 size-80 rounded-full bg-brand-wash opacity-40" aria-hidden="true" />

      <section className="relative flex w-full max-w-[390px] flex-col rounded-2xl border border-line bg-surface-1 p-7 shadow-panel">
        <div className="mb-8 flex items-center gap-3">
          <div className="grid size-11 place-items-center rounded-xl bg-brand text-lg font-bold tracking-tight text-text-on-accent">ST</div>
          <div className="min-w-0">
            <p className="text-sm font-semibold text-app-text">SuperiorTeams</p>
            <p className="mt-0.5 text-xs text-muted">Seu espaço de trabalho</p>
          </div>
          <ShieldCheck className="ml-auto text-brand-bright" size={19} aria-hidden="true" />
        </div>

        <div className="mb-5 grid size-12 place-items-center rounded-2xl bg-brand-wash text-brand-bright">
          <MicrosoftMark />
        </div>
        <h1 className="text-[23px] font-semibold leading-tight tracking-tight text-app-text">Entre com sua conta Microsoft</h1>
        <p className="mt-2 text-sm leading-relaxed text-muted">A entrada oficial será exibida em uma janela compacta. Sua senha e a verificação da conta ficam com a Microsoft.</p>

        {issue && (
          <div className="mt-5 flex items-start gap-2.5 rounded-xl border border-warning/30 bg-warning/10 p-3.5 text-sm text-warning" role="alert">
            <AlertCircle className="mt-0.5 shrink-0" size={16} />
            <span>{issue.message}</span>
          </div>
        )}

        <button
          className="mt-6 inline-flex min-h-11 w-full items-center justify-center gap-2.5 rounded-xl bg-brand px-4 text-sm font-semibold text-text-on-accent transition-colors hover:bg-brand-hover focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-brand-bright disabled:cursor-wait disabled:opacity-70"
          type="button"
          onClick={() => void startSignIn()}
          disabled={!canSignIn || signingIn}
        >
          {signingIn ? <LoaderCircle className="animate-spin" size={16} /> : <LockKeyhole size={16} />}
          <span>{signingIn ? "Aguardando a Microsoft…" : "Entrar com a Microsoft"}</span>
        </button>

        <div className="mt-5 flex items-start gap-2 border-t border-line pt-4 text-[11px] leading-relaxed text-muted">
          <LockKeyhole className="mt-0.5 shrink-0" size={13} aria-hidden="true" />
          <span>Autenticação oficial Microsoft com código PKCE e sessão guardada no cofre do sistema.</span>
        </div>
      </section>
    </main>
  );
}

function MicrosoftMark() {
  return <span className="grid grid-cols-2 gap-[3px]" aria-hidden="true">
    <i className="size-[9px] rounded-[2px] bg-brand-bright" />
    <i className="size-[9px] rounded-[2px] bg-brand" />
    <i className="size-[9px] rounded-[2px] bg-brand" />
    <i className="size-[9px] rounded-[2px] bg-brand-bright" />
  </span>;
}
