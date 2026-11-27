import { useState } from "react";
import {
  AudioLines, Camera, Check, ChevronDown, CircleHelp, DoorOpen, Headphones,
  Mic, MicOff, Monitor, Settings2, Sparkles, Volume2, VolumeX, Webcam,
} from "lucide-react";
import { Avatar } from "../../components/Avatar";
import { people } from "../mock/data";

type AudioChoice = "computer" | "phone" | "none";

export function PrejoinScreen({ title, onJoin }: { title: string; onJoin: () => void }) {
  const [cameraOn, setCameraOn] = useState(true);
  const [micOn, setMicOn] = useState(true);
  const [audioChoice, setAudioChoice] = useState<AudioChoice>("computer");
  const [volume, setVolume] = useState(82);
  const [softLight, setSoftLight] = useState(true);
  return (
    <section className="prejoin-screen flex [width:100%] [height:100%] [min-height:0] [flex-direction:column]" aria-label="Pré-ingresso mockado">
      <header className="meeting-page-header flex [min-height:82px] [flex:0_0_82px] [align-items:center] [gap:13px] [padding:10px_22px]">
        <div className="meeting-page-icon"><Webcam size={25} /></div>
        <div><h1>{title}</h1><p><span className="status-live-dot" /> 10:00 – 10:30 <i /> Organizado por Robert Frederico <i /> Canal Geral</p></div>
        <div className="meeting-header-actions flex [gap:7px] [margin-left:auto]"><button className="relative inline-flex !size-[38px] !min-w-[38px] items-center justify-center gap-1.5 rounded-[7px] !border !border-line bg-surface-2 !p-0 text-muted transition-colors hover:bg-surface-3 hover:text-app-text" aria-label="Informações da reunião"><CircleHelp size={19} /></button><button className="relative inline-flex !size-[38px] !min-w-[38px] items-center justify-center gap-1.5 rounded-[7px] !border !border-line bg-surface-2 !p-0 text-muted transition-colors hover:bg-surface-3 hover:text-app-text" aria-label="Abrir chat da reunião"><DoorOpen size={19} /></button></div>
      </header>
      <div className="prejoin-content grid [min-height:0] [flex:1] [grid-template-columns:minmax(0,_1.45fr)_minmax(360px,_.95fr)] [gap:22px] [padding:14px_22px_18px]">
        <div className="preview-column">
          <div className={`camera-preview ${cameraOn ? "camera-enabled" : "camera-disabled"}`}>
            {cameraOn ? <div className="mock-camera-person"><span>NB</span><small>Neverson Bento</small></div> : <div className="camera-off-state"><Camera size={36} /><b>Câmera desligada</b></div>}
            <div className="camera-device-badge"><i /> Logitech Brio 4K · 1080p</div>
            <button className="preview-effects [right:15px] cursor-pointer" onClick={() => setSoftLight((value) => !value)}><Sparkles size={15} /> {softLight ? "Filtros de segundo plano" : "Efeitos desativados"}</button>
            <button className={`device-toggle camera-toggle ${cameraOn ? "toggle-on" : ""}`} onClick={() => setCameraOn((value) => !value)}><Camera size={17} /> Câmera <i /></button>
            <button className={`device-toggle mic-toggle ${micOn ? "toggle-on" : ""}`} onClick={() => setMicOn((value) => !value)}>{micOn ? <Mic size={17} /> : <MicOff size={17} />} Microfone <span className="sound-bars"><i /><i /><i /></span><i className="toggle-knob" /></button>
          </div>
          <div className="preview-hints flex [align-items:center] [justify-content:space-between] [padding:12px_5px] text-muted [font-size:11px]"><span><Sparkles size={15} /> Ajuste de iluminação suave {softLight ? "ativado" : "desativado"}</span><button>Testar chamada de eco</button></div>
        </div>
        <aside className="device-settings">
          <section className="settings-card audio-card">
            <header><h2>Configurações de áudio</h2><button className="relative inline-flex h-8 min-w-8 items-center justify-center gap-1.5 rounded-[7px] border-0 bg-transparent px-[7px] text-muted transition-colors hover:bg-surface-2 hover:text-app-text" aria-label="Mais configurações"><Settings2 size={18} /></button></header>
            <AudioOption selected={audioChoice === "computer"} onClick={() => setAudioChoice("computer")} icon={<Monitor size={17} />} title="Áudio do computador" detail="Alto-falantes Realtek (Audio) · Mic Shure MV7" />
            <AudioOption selected={audioChoice === "phone"} onClick={() => setAudioChoice("phone")} icon={<Headphones size={17} />} title="Áudio do telefone" detail="Discar para o áudio da reunião ou receber chamada" />
            <AudioOption selected={audioChoice === "none"} onClick={() => setAudioChoice("none")} icon={<VolumeX size={17} />} title="Não usar áudio" detail="Entrar apenas com visualização para evitar microfonia" />
            <div className="volume-control"><label htmlFor="volume">Volume da saída <span>{volume}%</span></label><div><VolumeX size={15} /><input id="volume" type="range" min="0" max="100" value={volume} onChange={(event) => setVolume(Number(event.target.value))} /><Volume2 size={16} /></div></div>
          </section>
          <section className="settings-card waiting-card">
            <header><span>AGUARDANDO NO CHAT (3)</span><button>Ver todos</button></header>
            <div className="waiting-people flex [align-items:center] [gap:7px] text-app-text [font-size:10px]">{people.slice(0, 3).map((person) => <Avatar key={person.id} initials={person.initials} color={person.color} size="md" presence="online" />)}<span>Robert F., Rafael O. e Vitor H. já entraram</span></div>
          </section>
          <div className="join-actions flex [gap:8px] [margin-top:auto]"><button className="inline-flex min-h-[34px] items-center justify-center gap-2 whitespace-nowrap rounded-[7px] border border-brand bg-brand px-3 font-semibold text-text-on-accent transition-colors hover:border-brand-hover hover:bg-brand-hover active:bg-brand-pressed join-button" onClick={onJoin}><DoorOpen size={20} /> Ingressar agora</button><button className="inline-flex min-h-[34px] items-center justify-center gap-2 whitespace-nowrap rounded-[7px] border border-line bg-surface-1 px-3 font-semibold text-app-text transition-colors hover:bg-surface-2 devices-button"><Settings2 size={17} /> Dispositivos <ChevronDown size={14} /></button></div>
        </aside>
      </div>
      <footer className="prejoin-footer flex [min-height:40px] [align-items:center] [justify-content:space-between] [gap:10px] [padding:0_22px] [border-top:1px_solid_var(--line)] text-muted bg-surface-0 [font-size:10px]"><span><i><Check size={12} /></i> Criptografia de ponta a ponta ativa <b>·</b> <AudioLines size={15} /> Transcrição automática ativada pelo organizador</span><span>Opções de reunião <b>·</b> Ajuda</span></footer>
    </section>
  );
}

function AudioOption({ selected, onClick, icon, title, detail }: { selected: boolean; onClick: () => void; icon: React.ReactNode; title: string; detail: string }) {
  return <button className={`audio-option ${selected ? "audio-selected" : ""}`} onClick={onClick}>
    <span className={`radio-control ${selected ? "radio-selected" : ""}`}>{selected && <i />}</span><span className="audio-option-copy"><b>{title}</b><small>{detail}</small></span>{icon}
  </button>;
}
