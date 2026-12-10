use super::*;

pub(super) fn fixture_search_people() -> Vec<PersonSearchResult> {
    [
        ("Neverson Bento", "Engenharia de software", "NB", 0x52a788),
        ("Rafael Ozelin", "Desenvolvedor de software", "RO", 0x27a69a),
        (
            "Vitor Hugo Arthuzo",
            "Gerente de engenharia",
            "VH",
            0x7289a8,
        ),
        ("Camila Silva Nunes", "Design de produto", "CS", 0x7858ba),
        ("Robert Frederico", "Arquiteto de soluções", "RF", 0x55a9c8),
        (
            "Natan de Souza Costa",
            "Engenharia de plataforma",
            "NS",
            0xbf884b,
        ),
    ]
    .into_iter()
    .map(|(display_name, role, initials, tint)| PersonSearchResult {
        display_name: display_name.into(),
        role: role.into(),
        initials: initials.into(),
        tint,
    })
    .collect()
}

pub(super) fn fixture_search_teams() -> Vec<TeamSearchResult> {
    [
        ("Devs Sem Líderes", 0x7772b4),
        ("Produto", 0x4c9b83),
        ("Experiência do Cliente", 0xca8950),
    ]
    .into_iter()
    .map(|(name, tint)| TeamSearchResult {
        name: name.into(),
        tint,
    })
    .collect()
}

pub(super) fn fixture_search_channels() -> Vec<ChannelSearchResult> {
    [
        ("Devs Sem Líderes", "Geral"),
        ("Devs Sem Líderes", "Anúncios"),
        ("Devs Sem Líderes", "Hotfixes"),
        ("Devs Sem Líderes", "Planejamento"),
        ("Produto", "Geral"),
        ("Produto", "Roadmap"),
        ("Produto", "Pesquisa"),
        ("Experiência do Cliente", "Geral"),
        ("Experiência do Cliente", "Atendimento"),
        ("Experiência do Cliente", "Feedback"),
    ]
    .into_iter()
    .map(|(team_name, name)| ChannelSearchResult {
        team_name: team_name.into(),
        name: name.into(),
    })
    .collect()
}

pub(super) fn fixture_search_files() -> Vec<FileSearchResult> {
    [
        (
            "Proposta de arquitetura.pdf",
            "Robert Frederico",
            "Hoje, 14:16",
            "PDF",
        ),
        (
            "sprint-42-planejamento.xlsx",
            "Rafael Ozelin",
            "Ontem, 16:02",
            "Excel",
        ),
        (
            "Captura de tela 2026-11-09.png",
            "Neverson Bento",
            "9 de nov.",
            "Imagem",
        ),
        ("notas-da-reuniao.docx", "Camila Silva", "6 de nov.", "Word"),
    ]
    .into_iter()
    .map(|(file_name, sender, date, category)| FileSearchResult {
        file_name: file_name.into(),
        sender: sender.into(),
        date: date.into(),
        category: category.into(),
    })
    .collect()
}
