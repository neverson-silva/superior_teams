.pragma library

// Local UI fixtures. The production Rust adapter can later expose the same roles.
// `section` is a stable section id; `id` is the stable conversation key.
var conversations = [
    { chatId:"chat-fav-self", title:"Neverson Bento", preview:"Rascunho: revisar os pontos da reunião", initials:"NB", tint:"#52a788", time:"agora", unread:"", group:false, muted:false, section:"favorites", presence:"available", draft:true, mention:false, meeting:false, activeMeeting:false, avatar:false },
    { chatId:"chat-fav-design", title:"Design System", preview:"Camila: @Neverson os tokens estão prontos", initials:"DS", tint:"#7858ba", time:"14:30", unread:"2", group:true, muted:false, section:"favorites", presence:"", draft:false, mention:true, meeting:false, activeMeeting:true, avatar:true },
    { chatId:"chat-fav-product", title:"Produto · Planejamento trimestral", preview:"Você: compartilhei o documento atualizado", initials:"PP", tint:"#5488d2", time:"Ontem", unread:"", group:true, muted:true, section:"favorites", presence:"", draft:false, mention:false, meeting:false, activeMeeting:false, avatar:false },
    { chatId:"chat-devs", title:"Somente Devs - Sem Líderes Tóxicos", preview:"Robert: @Neverson corrigindo nossos azuis", typingNames:"Robert, Camila e Vitor", initials:"SD", tint:"#7772b4", time:"14:30", unread:"3", group:true, muted:false, section:"conversations", presence:"", draft:false, mention:true, meeting:false, activeMeeting:true, avatar:true },
    { chatId:"chat-rafael", title:"Rafael Ozelin", preview:"Você: acabou chega.", initials:"RO", tint:"#26a69a", time:"16/11", unread:"", group:false, muted:false, section:"conversations", presence:"available", profileId:"person-rafael", draft:false, mention:false, meeting:false, activeMeeting:false, avatar:true },
    { chatId:"chat-vitor", title:"Vitor Hugo Arthuzo", preview:"Você: hjahahah", initials:"VH", tint:"#7289a8", time:"10:59", unread:"1", group:false, muted:false, section:"conversations", presence:"busy", profileId:"person-vitor", draft:false, mention:false, meeting:false, activeMeeting:false, avatar:false },
    { chatId:"chat-platform", title:"Devs Plataforma Desenvolvedor", preview:"Você: plataforma", initials:"DP", tint:"#5488d2", time:"10:51", unread:"", group:true, muted:false, section:"conversations", presence:"", draft:false, mention:false, meeting:false, activeMeeting:false, avatar:false },
    { chatId:"chat-bank", title:"Bank", preview:"Você: hahaha 6 q criaram esse grupo...", initials:"BK", tint:"#d59845", time:"06/11", unread:"", group:true, muted:true, section:"conversations", presence:"", draft:false, mention:false, meeting:false, activeMeeting:false, avatar:false },
    { chatId:"chat-announcements", title:"Comunicados", preview:"📢 Atualização sobre o Plano de Saúde", initials:"📣", tint:"#3d9d91", time:"10:32", unread:"", group:true, muted:false, section:"conversations", presence:"", draft:false, mention:false, meeting:false, activeMeeting:false, avatar:false },
    { chatId:"chat-natan", title:"Natan de Souza Costa", preview:"Você: estou recebendo alguns erros...", initials:"NS", tint:"#bf884b", time:"10:01", unread:"", group:false, muted:false, section:"conversations", presence:"away", profileId:"person-natan", draft:false, mention:false, meeting:false, activeMeeting:false, avatar:true },
    { chatId:"chat-long", title:"Robert Frederico Antunes Oliveira Santos", preview:"Camila enviou uma imagem", initials:"RF", tint:"#55a9c8", time:"Segunda-feira", unread:"5", group:false, muted:false, section:"conversations", presence:"dnd", profileId:"person-robert", draft:false, mention:true, meeting:false, activeMeeting:false, avatar:false },
    { chatId:"chat-meeting", title:"Reunião de planejamento · 18 de novembro", preview:"Reunião iniciada", initials:"RP", tint:"#5b5fc7", time:"09:14", unread:"", group:true, muted:false, section:"conversations", presence:"", draft:false, mention:false, meeting:true, activeMeeting:false, avatar:false },
    { chatId:"chat-meusops-team", title:"MeusOps · Plantão de engenharia", preview:"Marina: incidente resolvido", initials:"MO", tint:"#d17c48", time:"08:42", unread:"4", group:true, muted:false, section:"meusops", presence:"", draft:false, mention:true, meeting:false, activeMeeting:false, avatar:false },
    { chatId:"chat-meusops-direct", title:"Marina Costa", preview:"Rascunho: confirmar o acompanhamento", initials:"MC", tint:"#b96f8b", time:"Ontem", unread:"", group:false, muted:false, section:"meusops", presence:"offline", profileId:"person-marina", draft:true, mention:false, meeting:false, activeMeeting:false, avatar:true },
    { chatId:"chat-meusops-muted", title:"Operações · Alertas e escalonamentos", preview:"Deploy concluído com sucesso", initials:"OA", tint:"#608b78", time:"Sexta-feira", unread:"2", group:true, muted:true, section:"meusops", presence:"", draft:false, mention:false, meeting:false, activeMeeting:true, avatar:false }
]

// Mock-only identity data for the person profile hover card. Group chats have
// no profileId, so their composite avatars never open a person profile.
var profiles = ({
    "person-rafael": { id: "person-rafael", chatTitle: "Rafael Ozelin", displayName: "Rafael Ozelin", initials: "RO", tint: "#26a69a", presence: "online", department: "Engenharia", jobTitle: "Desenvolvedor de software", email: "rafael.ozelin@example.com", localTime: "09:41" },
    "person-vitor": { id: "person-vitor", chatTitle: "Vitor Hugo Arthuzo", displayName: "Vitor Hugo Arthuzo", initials: "VH", tint: "#7289a8", photo: "assets/mock-profile-avatar.svg", presence: "busy", presenceText: "Em chamada · Disponível às 11:00", workingHoursText: "Horário de trabalho: 08:00–17:00", department: "GI: DESENVOLVIMENTO", jobTitle: "", email: "vitor.arthuzo@trinusco.com.br", localTime: "10:42", localTimeLabel: "10:42 · O mesmo fuso horário que o seu" },
    "person-natan": { id: "person-natan", chatTitle: "Natan de Souza Costa", displayName: "Natan de Souza Costa", initials: "NS", tint: "#bf884b", presence: "away", department: "Operações", jobTitle: "Analista de operações", email: "natan.costa@example.com", localTime: "09:41" },
    "person-robert": { id: "person-robert", chatTitle: "Robert Frederico Antunes Oliveira Santos", displayName: "Robert Frederico Antunes Oliveira Santos", initials: "RF", tint: "#55a9c8", presence: "dnd", department: "Engenharia", jobTitle: "Arquiteto de software", email: "robert.frederico@example.com", localTime: "09:41" },
    "person-marina": { id: "person-marina", chatTitle: "Marina Costa", displayName: "Marina Costa", initials: "MC", tint: "#b96f8b", presence: "offline", department: "Operações", jobTitle: "Coordenadora de operações", email: "marina.costa@example.com", localTime: "09:41" }
})

function profileFor(userId, displayName) {
    const name = String(displayName || "Pessoa desconhecida").trim()
    const keys = Object.keys(profiles)
    for (let i = 0; i < keys.length; ++i) {
        const person = profiles[keys[i]]
        if (person.id === userId || person.displayName.toLocaleLowerCase() === name.toLocaleLowerCase()) return person
    }
    const words = name.split(/\s+/).filter(Boolean)
    const initials = words.length > 1 ? (words[0][0] + words[words.length - 1][0]).toUpperCase() : (words[0] || "?").slice(0, 2).toUpperCase()
    return { id: userId || "mock-person", chatTitle: name, displayName: name, initials: initials, tint: "#7772b4", presence: "offline" }
}

function initialMessagesFor(title, initials, tint) {
    const participant = title === "Rafael Ozelin"
        ? { author: "Rafael Ozelin", initials: "RO", tint: "#27a69a", body: "Oi! Deixei os arquivos da conversa compartilhados na guia ao lado." }
        : title === "Vitor Hugo Arthuzo"
            ? { author: "Vitor Hugo Arthuzo", initials: "VH", tint: "#7289a8", body: "Vamos revisar isso juntos na próxima reunião." }
            : { author: title, initials: initials, tint: tint, body: "Conversa de demonstração local. Escreva uma mensagem para continuar." }
    return [
        { author: "Neverson Bento", initials: "NB", tint: "#52a788", time: "09:42", date: "2026-11-09", body: "Oi, pessoal! Como estamos com as últimas atualizações?", contentJson: "", mine: true, reaction: "", hasAttachment: false, important: false },
        { author: participant.author, initials: participant.initials, tint: participant.tint, time: "10:08", date: "2026-11-09", body: participant.body, contentJson: "", mine: false, reaction: "", hasAttachment: false, important: false }
    ]
}
