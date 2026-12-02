export type MockPerson = {
  id: string;
  name: string;
  initials: string;
  color: string;
  presence: "online" | "busy" | "away" | "offline";
};

export const people: MockPerson[] = [
  { id: "robert", name: "Robert Frederico", initials: "RF", color: "var(--avatar-violet)", presence: "online" },
  { id: "rafael", name: "Rafael Ozelin", initials: "RO", color: "var(--avatar-teal)", presence: "online" },
  { id: "neverson", name: "Neverson Bento", initials: "NB", color: "var(--avatar-green)", presence: "online" },
  { id: "vitor", name: "Vitor Hugo Arthuzo", initials: "VH", color: "var(--avatar-slate)", presence: "away" },
  { id: "camila", name: "Camila Silva Nunes", initials: "CS", color: "var(--avatar-purple)", presence: "busy" },
  { id: "natan", name: "Natan de Souza Costa", initials: "NS", color: "var(--avatar-amber)", presence: "online" },
];

export type MockChat = {
  id: string;
  title: string;
  preview: string;
  time: string;
  initials: string;
  color: string;
  unread?: number;
  isGroup?: boolean;
};

export const chats: MockChat[] = [
  { id: "devs", title: "Somente Devs - Sem Líderes Tóxicos", preview: "Usuário adicionado", time: "27/10", initials: "⌘", color: "var(--avatar-violet)", unread: 3, isGroup: true },
  { id: "rafael", title: "Rafael Ozelin", preview: "Você: acabou chega.", time: "16/11", initials: "RO", color: "var(--avatar-violet)" },
  { id: "vitor", title: "Vitor Hugo Arthuzo", preview: "Você: hjahahah", time: "10:59", initials: "VH", color: "var(--avatar-rose)", unread: 1 },
  { id: "platform", title: "Devs Plataforma Desenvolvedor", preview: "Você: plataforma", time: "10:51", initials: "DP", color: "var(--avatar-blue)" },
  { id: "bank", title: "Bank", preview: "Você: hahaha 6 q criaram esse grupo...", time: "06/11", initials: "BK", color: "var(--avatar-amber)" },
  { id: "comms", title: "Comunicados", preview: "📢 Atualização sobre o Plano de Saúde", time: "10:32", initials: "📣", color: "var(--avatar-teal)" },
  { id: "natan", title: "Natan de Souza Costa", preview: "Você: estou recebendo alguns erros...", time: "10:01", initials: "NS", color: "var(--avatar-amber)" },
];

export type MockMessage = {
  id: number;
  author: string;
  initials: string;
  color: string;
  time: string;
  text: string;
  mine?: boolean;
  reaction?: string;
  quote?: string;
};

export const initialMessages: MockMessage[] = [
  { id: 1, author: "Você", initials: "NB", color: "var(--avatar-green)", time: "14:01", text: "vitor gerente, tá bem tóxico não tá??\nq q vcs tão achando??? pra mim tá nível nagasaki", mine: true },
  { id: 2, author: "Robert Frederico Antunes Oliveira Santos", initials: "RF", color: "var(--avatar-cyan)", time: "14:16", text: "Kkkkkkkkkkkkkkk\nCorrigindo nossos azuis", reaction: "😜 👀 2" },
  { id: 3, author: "Rafael Ozelin", initials: "RO", color: "var(--avatar-teal)", time: "14:16", text: "pagode na conta \\o/" },
  { id: 4, author: "Você", initials: "NB", color: "var(--avatar-green)", time: "14:23", text: "HAHAHAHAH", mine: true },
  { id: 5, author: "Robert Frederico Antunes Oliveira Santos", initials: "RF", color: "var(--avatar-cyan)", time: "14:30", text: "Só até eu pagar todos os credores kkkkk", quote: "Rafael Ozelin · pagode na conta \\o/" },
  { id: 6, author: "Você", initials: "NB", color: "var(--avatar-green)", time: "15:17", text: "o meu caiu, já sumiu. paga automático kkkk", mine: true },
];

export type MockEvent = {
  id: string;
  day: number;
  start: number;
  duration: number;
  title: string;
  time: string;
  detail: string;
  color: "purple" | "green" | "orange" | "blue" | "red";
  status?: string;
};

export const events: MockEvent[] = [
  { id: "code-review", day: 0, start: 15, duration: 1.5, title: "Code Review & Refactor Core", time: "15:00 – 16:30", detail: "Salão Principal Devs", color: "blue" },
  { id: "daily", day: 1, start: 10, duration: 1, title: "Daily – Sync Devs Sem Líderes", time: "10:00 – 10:45", detail: "Canal Geral · 6 participantes", color: "purple", status: "Faltam 25 min" },
  { id: "hotfix", day: 1, start: 11.25, duration: 1, title: "Alinhamento Hotfix Produção", time: "11:15 – 12:15", detail: "Crítico · Canal Hotfixes", color: "red", status: "Organizador: Neverson" },
  { id: "squad", day: 1, start: 14, duration: 1, title: "Squad Finance & DX", time: "14:00 – 15:00", detail: "Recorrente semanal", color: "green", status: "Confirmado" },
  { id: "review", day: 2, start: 10, duration: 1.5, title: "Review Arquitetura Microsoft", time: "10:00 – 11:30", detail: "Discussão sobre bundle splitting e novas esteiras...", color: "purple", status: "Canal Devs Geral" },
  { id: "approval", day: 2, start: 14.5, duration: 1, title: "Aprovação PR Plataforma", time: "14:30 – 15:30", detail: "Vitor Hugo Arthuzo", color: "orange", status: "Provisório" },
  { id: "live", day: 3, start: 11.5, duration: 1.5, title: "[GO] Live Mensal – novembro", time: "11:30 – 13:00", detail: "Apresentação de resultados e atualizações", color: "purple", status: "Transmissão All-hands" },
  { id: "retro", day: 4, start: 10, duration: 1, title: "Retrospectiva Quinzenal", time: "10:00 – 11:00", detail: "Miro Board / Todos os Devs", color: "purple", status: "Confirmado" },
  { id: "friday", day: 4, start: 17, duration: 1, title: "Sextou & Jogatina", time: "17:00 – 18:00", detail: "Sem pauta · Canal Geral", color: "green", status: "" },
];

export const meetingCode = `# Configuração de Rollout e Resiliência do Serviço de Checkout
apiVersion: apps/v1
kind: Deployment
metadata:
  name: core-payment-dispatcher
  namespace: production-latam
spec:
  replicas: 12 # autoscale ativo até 30 pods
  strategy:
    type: RollingUpdate
  resources:
    limits: { cpu: "2000m", memory: "2048Mi" }
    requests: { cpu: "500m", memory: "512Mi" }`;
