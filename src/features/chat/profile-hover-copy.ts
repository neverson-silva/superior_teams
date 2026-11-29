const copy = {
  "pt-BR": {
    profileActions: "Ações do perfil",
    chat: "Conversar",
    org: "Ver perfil e organograma",
    video: "Iniciar chamada de vídeo",
    audio: "Iniciar chamada de áudio",
    linkedin: "LinkedIn indisponível",
    quickMessage: "Enviar uma mensagem rápida",
    presenceLoading: "Carregando presença…",
    presenceUnavailable: "Presença indisponível",
    workHours: "Informações de contato",
    department: "Departamento",
    jobTitle: "Cargo",
    email: "Email",
    profile: "Perfil",
    showMore: "Mostrar mais",
    profileLoading: "Carregando perfil…",
    profileUnavailable: "Não foi possível carregar os dados do perfil.",
    retry: "Tentar novamente",
    noContact: "Nenhuma informação de contato disponível.",
    unknownUser: "Pessoa do Teams",
  },
  en: {
    profileActions: "Profile actions",
    chat: "Chat",
    org: "View profile and organization chart",
    video: "Start a video call",
    audio: "Start an audio call",
    linkedin: "LinkedIn unavailable",
    quickMessage: "Send a quick message",
    presenceLoading: "Loading presence…",
    presenceUnavailable: "Presence unavailable",
    workHours: "Contact information",
    department: "Department",
    jobTitle: "Job title",
    email: "Email",
    profile: "Profile",
    showMore: "Show more",
    profileLoading: "Loading profile…",
    profileUnavailable: "Profile information could not be loaded.",
    retry: "Try again",
    noContact: "No contact information is available.",
    unknownUser: "Teams user",
  },
} as const;

export type ProfileHoverCopy = (typeof copy)[keyof typeof copy];

export function profileHoverCopy(locale?: string): ProfileHoverCopy {
  const language = (locale ?? (typeof navigator === "undefined" ? "en" : navigator.language)).toLowerCase();
  return language.startsWith("pt") ? copy["pt-BR"] : copy.en;
}
