import { useCallback, useEffect, useRef, useState } from "react";
import {
  AlertCircle, Camera, CameraOff, Check, ChevronDown, Mic, MicOff, Sparkles, Video,
} from "lucide-react";

type DeviceList = { cameras: MediaDeviceInfo[]; microphones: MediaDeviceInfo[] };

export function PrejoinScreen({
  title,
  onJoin,
  joining,
  joinIssue,
  onCancel,
}: {
  title: string;
  onJoin: () => void;
  joining: boolean;
  joinIssue: string;
  onCancel: () => void;
}) {
  const videoRef = useRef<HTMLVideoElement>(null);
  const streamRef = useRef<MediaStream | null>(null);
  const [cameraOn, setCameraOn] = useState(true);
  const [micOn, setMicOn] = useState(true);
  const [captureAttempt, setCaptureAttempt] = useState(0);
  const [cameraReady, setCameraReady] = useState(false);
  const [devices, setDevices] = useState<DeviceList>({ cameras: [], microphones: [] });
  const [cameraId, setCameraId] = useState("");
  const [microphoneId, setMicrophoneId] = useState("");
  const [deviceState, setDeviceState] = useState<"requesting" | "ready" | "denied" | "unavailable">("requesting");
  const [deviceIssue, setDeviceIssue] = useState("");

  const refreshDevices = useCallback(async () => {
    if (!navigator.mediaDevices?.enumerateDevices) return;
    try {
      const available = await navigator.mediaDevices.enumerateDevices();
      const cameras = available.filter((device) => device.kind === "videoinput");
      const microphones = available.filter((device) => device.kind === "audioinput");
      setDevices({ cameras, microphones });
      setCameraId((current) => current && cameras.some((device) => device.deviceId === current) ? current : "");
      setMicrophoneId((current) => current && microphones.some((device) => device.deviceId === current) ? current : "");
      return { cameras, microphones };
    } catch {
      return undefined;
    }
  }, []);

  useEffect(() => {
    let active = true;
    let pendingTracks: MediaStreamTrack[] = [];
    const acquire = async () => {
      streamRef.current?.getTracks().forEach((track) => track.stop());
      streamRef.current = null;
      if (videoRef.current) videoRef.current.srcObject = null;
      setDeviceIssue("");

      if (!navigator.mediaDevices?.getUserMedia) {
        setDeviceState("unavailable");
        setCameraReady(false);
        setDeviceIssue("Este ambiente não disponibilizou a API de câmera e microfone.");
        return;
      }

      setDeviceState("requesting");
      setCameraReady(false);
      const tracks = pendingTracks;
      const issues: string[] = [];
      if (cameraOn) {
        try {
          const cameraStream = await navigator.mediaDevices.getUserMedia({
            audio: false,
            video: { ...(cameraId ? { deviceId: { exact: cameraId } } : {}), width: { ideal: 1280 }, height: { ideal: 720 }, frameRate: { ideal: 24, max: 30 } },
          });
          tracks.push(...cameraStream.getVideoTracks());
        } catch (error) {
          issues.push(mediaErrorMessage(error, "Não foi possível acessar a câmera."));
        }
      }
      if (micOn) {
        try {
          const audioStream = await navigator.mediaDevices.getUserMedia({
            audio: microphoneId ? { deviceId: { exact: microphoneId } } : true,
            video: false,
          });
          tracks.push(...audioStream.getAudioTracks());
        } catch (error) {
          issues.push(mediaErrorMessage(error, "Não foi possível acessar o microfone."));
        }
      }

      if (!active) {
        tracks.forEach((track) => track.stop());
        return;
      }
      const stream = new MediaStream(tracks);
      streamRef.current = stream;
      setCameraReady(stream.getVideoTracks().length > 0);
      if (videoRef.current) {
        videoRef.current.srcObject = stream;
        if (stream.getVideoTracks().length) void videoRef.current.play().catch(() => {});
      }
      await refreshDevices();
      if (!active) return;
      const cameraReady = !cameraOn || stream.getVideoTracks().length > 0;
      const micReady = !micOn || stream.getAudioTracks().length > 0;
      setDeviceState(cameraReady && micReady ? "ready" : issues.some((issue) => /permiss|autoriz|negad/i.test(issue)) ? "denied" : "unavailable");
      setDeviceIssue(issues.join(" "));
    };

    void acquire();
    return () => {
      active = false;
      pendingTracks.forEach((track) => track.stop());
      pendingTracks = [];
      streamRef.current?.getTracks().forEach((track) => track.stop());
      streamRef.current = null;
      if (videoRef.current) videoRef.current.srcObject = null;
    };
  }, [cameraId, cameraOn, captureAttempt, microphoneId, micOn, refreshDevices]);

  useEffect(() => {
    const mediaDevices = navigator.mediaDevices;
    if (!mediaDevices?.addEventListener) return;
    const onDeviceChange = () => { void refreshDevices(); };
    mediaDevices.addEventListener("devicechange", onDeviceChange);
    return () => mediaDevices.removeEventListener("devicechange", onDeviceChange);
  }, [refreshDevices]);

  return (
    <main className="meeting-prejoin" aria-label="Pré-ingresso na reunião">
      <header className="meeting-prejoin__header">
        <div className="meeting-prejoin__brand"><span><Video size={19} /></span><div><b>Superior Teams</b><small>Pré-ingresso</small></div></div>
        <div className="meeting-prejoin__title"><span className="meeting-prejoin__live-dot" /><div><h1>{title || "Reunião instantânea"}</h1><p>Confira seus dispositivos antes de abrir o Teams</p></div></div>
      </header>

      <div className="meeting-prejoin__content">
        <section className="meeting-prejoin__preview-column" aria-label="Prévia local de câmera">
          <div className={`meeting-prejoin__preview ${cameraOn ? "is-camera-on" : "is-camera-off"}`}>
            {cameraOn && <video ref={videoRef} autoPlay muted playsInline aria-label="Prévia da câmera" />}
            {!cameraOn && <div className="meeting-prejoin__camera-off"><CameraOff size={36} /><b>Câmera desligada</b><span>As outras pessoas não verão seu vídeo.</span></div>}
            {cameraOn && deviceState !== "requesting" && !cameraReady && <div className="meeting-prejoin__camera-off"><CameraOff size={36} /><b>Prévia indisponível</b><span>Você ainda pode continuar para o Microsoft Teams.</span></div>}
            {cameraOn && deviceState === "requesting" && <div className="meeting-prejoin__preview-status">Conectando à câmera…</div>}
            <div className="meeting-prejoin__privacy"><span><Check size={13} /></span> Sua prévia é privada</div>
            <div className="meeting-prejoin__preview-controls">
              <button type="button" aria-pressed={cameraOn} className={cameraOn ? "is-active" : ""} onClick={() => setCameraOn((value) => !value)}>
                {cameraOn ? <Camera size={17} /> : <CameraOff size={17} />}<span>Câmera</span><i />
              </button>
              <button type="button" aria-pressed={micOn} className={micOn ? "is-active" : ""} onClick={() => setMicOn((value) => !value)}>
                {micOn ? <Mic size={17} /> : <MicOff size={17} />}<span>Microfone</span><i />
              </button>
            </div>
          </div>
          <div className="meeting-prejoin__device-status" role="status" aria-live="polite">
            <span className={`meeting-prejoin__status-dot status-${deviceState}`} />
            {deviceState === "requesting" ? "Solicitando acesso aos dispositivos…" : deviceState === "ready" ? "Dispositivos prontos para a prévia" : deviceIssue || "Dispositivo indisponível"}
            {(deviceState === "denied" || deviceState === "unavailable") && <button type="button" onClick={() => setCaptureAttempt((attempt) => attempt + 1)}>Tentar novamente</button>}
          </div>
          <div className="meeting-prejoin__info"><Sparkles size={16} /><span>Esta tela testa apenas a prévia local. O Microsoft Teams abrirá em outra janela; confirme nele a câmera e o microfone da chamada.</span></div>
        </section>

        <aside className="meeting-prejoin__settings">
          <section className="meeting-prejoin__card">
            <header><div><h2>Prévia de dispositivos</h2><p>Selecione a câmera e o microfone para verificar o acesso local</p></div><Mic size={19} /></header>

            <div className="meeting-prejoin__device-selectors">
              <DeviceSelect label="Câmera" icon={<Camera size={15} />} value={cameraId} devices={devices.cameras} emptyLabel="Nenhuma câmera detectada" onChange={setCameraId} />
              <DeviceSelect label="Microfone" icon={<Mic size={15} />} value={microphoneId} devices={devices.microphones} emptyLabel="Nenhum microfone detectado" onChange={setMicrophoneId} />
            </div>
          </section>

          {deviceIssue && <div className="meeting-prejoin__error" role="alert"><AlertCircle size={17} /><span>{deviceIssue}</span></div>}
          {joinIssue && <div className="meeting-prejoin__error" role="alert"><AlertCircle size={17} /><span>{joinIssue}</span></div>}

          <div className="meeting-prejoin__actions">
            <button type="button" className="meeting-prejoin__secondary" onClick={onCancel}>Cancelar</button>
            <button type="button" className="meeting-prejoin__join" onClick={onJoin} disabled={joining}>
              {joining ? <span className="meeting-prejoin__spinner" /> : <ChevronDown className="meeting-prejoin__join-icon" size={18} />}
              {joining ? "Abrindo o Teams…" : "Continuar no Teams"}
            </button>
          </div>
          <p className="meeting-prejoin__disclaimer">A chamada, os participantes, o chat e o compartilhamento de tela são gerenciados pelo cliente Microsoft Teams.</p>
        </aside>
      </div>
    </main>
  );
}

function DeviceSelect({ label, icon, value, devices, emptyLabel, onChange, disabled = false }: {
  label: string;
  icon: React.ReactNode;
  value: string;
  devices: MediaDeviceInfo[];
  emptyLabel: string;
  onChange: (value: string) => void;
  disabled?: boolean;
}) {
  return <label className={`meeting-prejoin__device-select ${disabled ? "is-disabled" : ""}`}>
    <span>{icon}{label}</span>
    <span className="meeting-prejoin__select-wrap"><select aria-label={label} value={value} disabled={disabled || devices.length === 0} onChange={(event) => onChange(event.target.value)}>
      {devices.length === 0 ? <option value="">{emptyLabel}</option> : <><option value="">Padrão do sistema</option>{devices.map((device, index) => <option key={device.deviceId || index} value={device.deviceId}>{device.label || `${label} ${index + 1}`}</option>)}</>}
    </select><ChevronDown size={14} /></span>
  </label>;
}

function mediaErrorMessage(error: unknown, fallback: string) {
  if (error instanceof DOMException) {
    if (error.name === "NotAllowedError" || error.name === "SecurityError") return "A permissão foi negada. Verifique as permissões de privacidade do Superior Teams ou do ambiente gráfico e tente novamente.";
    if (error.name === "NotFoundError" || error.name === "DevicesNotFoundError") return "Nenhum dispositivo correspondente foi encontrado.";
    if (error.name === "NotReadableError" || error.name === "TrackStartError") return "O dispositivo está sendo usado por outro aplicativo.";
  }
  return fallback;
}
