import { useEffect, useState } from "react";
import {
  ArrowDownToLine, Camera, CameraOff, ChevronDown, Grid2X2,
  Maximize, MessageSquare, Mic, MicOff, MoreHorizontal, MonitorUp, PhoneOff,
  Smile, Users,
} from "lucide-react";
import { Avatar } from "../../components/Avatar";
import { meetingCode, people } from "../mock/data";

export function LiveMeetingScreen({ title, onLeave }: { title: string; onLeave: () => void }) {
  const [micOn, setMicOn] = useState(true);
  const [cameraOn, setCameraOn] = useState(true);
  const [sharing, setSharing] = useState(true);
  const [chatOpen, setChatOpen] = useState(true);
  const [seconds, setSeconds] = useState(18 * 60 + 42);
  const [reaction, setReaction] = useState<string | null>(null);

  useEffect(() => {
    const timer = window.setInterval(() => setSeconds((value) => value + 1), 1000);
    return () => window.clearInterval(timer);
  }, []);

  const elapsed = `${String(Math.floor(seconds / 60)).padStart(2, "0")}:${String(seconds % 60).padStart(2, "0")}`;
  return (
    <section className="live-screen flex [width:100%] [height:100%] [min-height:0] [flex-direction:column] bg-live-meeting-bg" aria-label="Reunião ao vivo mockada">
      <header className="live-toolbar flex [min-height:54px] [flex:0_0_54px] [align-items:center] [gap:6px] [overflow-x:auto] [padding:0_10px] [border-bottom:1px_solid_var(--line)] bg-surface-0 [scrollbar-width:none]">
        <div className="recording-indicator"><i /> <b>REC</b><span>{elapsed}</span></div>
        <h1>{title}</h1><span className="lock-indicator">♙</span>
        <div className="network-indicator"><i /><span>Rede<br />Estável <small>(18ms)</small></span></div>
        <button className="live-tool-button"><Users size={16} /> Pessoas <small>6</small></button>
        <button className={`live-tool-button ${chatOpen ? "tool-active" : ""}`} onClick={() => setChatOpen((value) => !value)}><MessageSquare size={16} /> Chat <i /></button>
        <button className="live-tool-button"><Smile size={16} /> Reagir <ChevronDown size={13} /></button>
        <button className={`live-tool-button share-button ${sharing ? "tool-active" : ""}`} onClick={() => setSharing((value) => !value)}><MonitorUp size={16} /> {sharing ? "Compartilhando" : "Compartilhar"}<i /></button>
        <button className="relative inline-flex h-8 min-w-8 items-center justify-center gap-1.5 rounded-[7px] border-0 bg-transparent px-[7px] text-muted transition-colors hover:bg-surface-2 hover:text-app-text" aria-label="Mais ações da reunião"><MoreHorizontal size={18} /></button>
        <button className={`live-icon-toggle ${cameraOn ? "" : "muted"}`} onClick={() => setCameraOn((value) => !value)} aria-label={cameraOn ? "Desligar câmera" : "Ligar câmera"}>{cameraOn ? <Camera size={17} /> : <CameraOff size={17} />}</button>
        <button className={`live-icon-toggle ${micOn ? "" : "muted"}`} onClick={() => setMicOn((value) => !value)} aria-label={micOn ? "Silenciar microfone" : "Ativar microfone"}>{micOn ? <Mic size={17} /> : <MicOff size={17} />}</button>
        <button className="leave-button" onClick={onLeave}><PhoneOff size={15} /> Sair</button>
        <button className="relative inline-flex h-8 min-w-8 items-center justify-center gap-1.5 rounded-[7px] border-0 bg-transparent px-[7px] text-muted transition-colors hover:bg-surface-2 hover:text-app-text" aria-label="Layout"><Grid2X2 size={17} /></button>
        <button className="relative inline-flex h-8 min-w-8 items-center justify-center gap-1.5 rounded-[7px] border-0 bg-transparent px-[7px] text-muted transition-colors hover:bg-surface-2 hover:text-app-text" aria-label="Tela cheia"><Maximize size={16} /></button>
      </header>
      <div className="share-strip"><MonitorUp size={15} /> Você está visualizando a tela de <b>Robert Frederico Antunes Oliveira Santos</b><code>VS CODE · PLATFORM SYNC</code><div /><button><ArrowDownToLine size={14} /> Desencaixar</button></div>
      <div className={`live-content ${chatOpen ? "with-chat" : ""}`}>
        <div className="shared-workspace">
          <div className="shared-code-panel"><header><span>▣ auth-service/deploy/k8s-manifest.yaml</span><small>— branch: fix/webhook-payment-timeout</small><b>K8S CLUSTER #04 PROD <i /></b></header><pre>{meetingCode}</pre><div className="terminal-panel"><div>Terminal: zsh - production log stream <span>● streaming (142 msg/s)</span></div><pre>[2026-11-27 15:42:01] INFO Deployment rollout core-payment-dispatcher complete: 12/12 available<br />[2026-11-27 15:42:02] DEBUG Webhook listener registered at /api/v2/pagamentos/notify<br />[2026-11-27 15:42:04] INFO Zero erros reportados nas últimas 12.000 requisições simuladas.</pre></div><div className="sharing-notice"><i /> Robert Frederico está compartilhando tela</div></div>
          <aside className="metrics-panel"><span className="eyebrow">MÉTRICAS EM TEMPO REAL</span><h2>Deploy Health & Latência <b>Saudável</b></h2><div className="latency-card"><strong>Latência p99 <em>(Staging vs Prod)</em></strong><b>14.2 ms <small>(-38%)</small></b><div className="chart"><svg viewBox="0 0 320 90" preserveAspectRatio="none" aria-hidden="true"><path d="M0 69 C34 65 38 56 77 61 S131 72 163 48 S211 20 246 35 S285 16 320 10" /><path className="chart-fill" d="M0 69 C34 65 38 56 77 61 S131 72 163 48 S211 20 246 35 S285 16 320 10 V90 H0 Z" /></svg></div><footer><span>-15m</span><span>-10m</span><span>-5m</span><span>Agora</span></footer></div><div className="metric-tiles"><article><small>Throughput</small><b>4.82k <em>req/s</em></b><span>↗ +14.2% capacidade</span></article><article><small>Taxa de Erro HTTP</small><b>0.002%</b><span>◎ Limiar 0.05%</span></article></div><article className="speaker-card"><Avatar initials="RF" color="var(--avatar-violet)" size="lg" /><div><b>Robert Frederico (Apresentador)</b><p>“Já atualizei os valores de réplica. Podem aprovar o PR que a esteira já está…”</p></div></article><div className="floating-reactions" aria-live="polite">{reaction && <span>{reaction}</span>}</div></aside>
        </div>
        {chatOpen && <MeetingChat />}
      </div>
      <footer className="participant-dock">
        <div className="participant-tiles">{people.slice(0, 5).map((person, index) => <article key={person.id} className={`participant-tile participant-${index}`}><div className="participant-scene"><Avatar initials={person.initials} color={person.color} size="xl" presence={person.presence} /><span className="camera-glow" /></div><div className="participant-label">{person.name}{index === 1 && <b> • Falando</b>}<span>{index === 3 && <MicOff size={13} />}{index === 0 && <Mic size={13} />}</span></div></article>)}</div>
        <div className="meeting-controls flex [align-items:center] [justify-content:center] [gap:8px]"><button onClick={() => setMicOn((value) => !value)} className={micOn ? "" : "control-off"}>{micOn ? <Mic size={17} /> : <MicOff size={17} />}<span>Microfone</span><ChevronDown size={12} /></button><button onClick={() => setCameraOn((value) => !value)} className={cameraOn ? "" : "control-off"}>{cameraOn ? <Camera size={17} /> : <CameraOff size={17} />}<span>Câmera</span><ChevronDown size={12} /></button><button onClick={() => setSharing((value) => !value)} className={sharing ? "control-active" : ""}><MonitorUp size={17} /><span>Compartilhar</span><ChevronDown size={12} /></button><button onClick={() => setReaction("👏")}><Smile size={17} /><span>Reagir</span></button><button onClick={() => setChatOpen((value) => !value)}><MessageSquare size={17} /><span>Chat</span></button><button onClick={onLeave} className="control-end"><PhoneOff size={17} /><span>Sair</span></button></div>
      </footer>
    </section>
  );
}

function MeetingChat() {
  return <aside className="meeting-chat-panel"><header><MessageSquare size={17} /><h2>Chat da Reunião</h2><b>4 novos</b><button aria-label="Mais opções"><MoreHorizontal size={17} /></button></header><div className="meeting-chat-scroll"><div className="meeting-started">Reunião iniciada às 15:20 • Gravando</div><ChatLine person={people[1]} time="15:32" text="pagode na conta \\o/" reaction="😆 3" /><ChatLine person={people[0]} time="15:34" text="Só até eu pagar todos os credores kkkkk" quote="Rafael Ozelin: pagode na conta \\o/" reaction="❤️ 2" /><div className="meeting-chat-mine"><time>15:38&nbsp;&nbsp; Você</time><p>o meu caiu, já sumiu. paga automático kkkk</p><small>✓✓ Entregue</small></div><ChatLine person={people[3]} time="15:40" text="@Robert os webhooks de fallback do Stripe tão respondendo em staging? Posso rodar a suíte E2E agora?" /><ChatLine person={people[4]} time="15:41" text="PR de aprovação da esteira mesclado com sucesso! 🚀" /></div><div className="meeting-chat-compose"><input placeholder="Digite uma mensagem para a reunião..." aria-label="Mensagem mockada" /><div><button aria-label="Formatar"><b>B</b></button><button aria-label="Emoji"><Smile size={15} /></button><button aria-label="Anexar">＋</button><button aria-label="GIF">GIF</button><button aria-label="Enviar">➤</button></div></div></aside>;
}

function ChatLine({ person, time, text, quote, reaction }: { person: (typeof people)[number]; time: string; text: string; quote?: string; reaction?: string }) {
  return <article className="meeting-chat-line"><Avatar initials={person.initials} color={person.color} size="sm" /><div><header><b>{person.name}</b><time>{time}</time></header>{quote && <blockquote>{quote}</blockquote>}<p>{text}</p>{reaction && <small>{reaction}</small>}</div></article>;
}
