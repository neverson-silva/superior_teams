import QtQuick

QtObject {
    // Mirrors the React chat typography tokens from app-desktop/src/styles.css.
    // Qt.application.font.family is the platform UI font (system-ui on macOS).
    readonly property string chatFontFamily: Qt.application.font.family
    readonly property int chatBodySize: 14
    readonly property int chatBodyLineHeight: 20
    readonly property int chatSenderSize: 12
    readonly property int chatMetaSize: 11
    readonly property int conversationHeaderHeight: 60
    // ChatScreen passes size="md" to ConversationAvatar, which maps to the
    // shared `chat` Avatar size (30px). The 36px chat-header token is used by
    // the empty-state placeholder, not the selected conversation avatar.
    readonly property int conversationAvatarSize: 30
    readonly property int conversationIconButtonSize: 32
    readonly property int messageAvatarSize: 30
    // Tailwind --spacing-chat-avatar-gutter in the React conversation rail.
    readonly property int chatMessageAvatarGutter: 9
    // Mirrors the React conversation rail: mx-auto, max-w-chat-rail (66rem),
    // px-5, @sm/chat:px-8 and @2xl/chat:px-9. These are logical CSS px.
    readonly property int chatMessageRailMaxWidth: 1056
    readonly property int chatMessageInlinePadding: 15
    // Native Teams sample: a 630px long bubble on an 803px inner rail (78.5%).
    // The Qt rail is 805px in the matched capture, so 0.783 yields 630px.
    readonly property real chatMessageBubbleMaxWidthRatio: 0.783
    // Runtime-measured Teams quote card width at the matched 2x Retina scale:
    // long previews cap near 460 logical px, while shorter cards remain content-sized.
    readonly property int messageQuoteMaxWidth: 460
    function chatMessageRailInset(availableWidth) {
        const railWidth = Math.min(availableWidth, chatMessageRailMaxWidth)
        const responsivePadding = railWidth >= 672 ? 36 : railWidth >= 384 ? 32 : 20
        return Math.max(0, (availableWidth - railWidth) / 2) + responsivePadding
    }
    property bool dark: true
    property string variant: "dark"
    readonly property bool highContrast: variant === "highContrast"
    readonly property color appBg: highContrast ? (dark ? "#000000" : "#ffffff") : variant === "classic" ? (dark ? "#1b1b1b" : "#f3f3f3") : dark ? "#131317" : "#ebebeb"
    readonly property color surface0: highContrast ? (dark ? "#000000" : "#ffffff") : variant === "classic" ? (dark ? "#303030" : "#e8e8e8") : dark ? "#2c2b2e" : "#f5f5f5"
    readonly property color surface1: highContrast ? (dark ? "#000000" : "#ffffff") : variant === "classic" ? (dark ? "#1b1b1b" : "#f3f3f3") : dark ? "#1f1f1f" : "#ffffff"
    readonly property color surface2: highContrast ? (dark ? "#000000" : "#ffffff") : variant === "classic" ? (dark ? "#292929" : "#ededed") : dark ? "#29292e" : "#f0f0fa"
    readonly property color surface3: highContrast ? (dark ? "#000000" : "#ffffff") : variant === "classic" ? (dark ? "#3c3c3c" : "#dedede") : dark ? "#35353b" : "#e5e2e1"
    // Matches the React/Tauri `bg-search-surface` token.
    readonly property color searchInputBackground: highContrast ? surface1 : "#292929"
    readonly property color profileDialogBackground: highContrast ? surface1 : dark ? "#292929" : "#ffffff"
    readonly property color profileDialogBorder: highContrast ? line : dark ? "#525252" : "#c8c8cc"
    readonly property color profileQuickMessageBackground: highContrast ? surface1 : dark ? "#1f1f1f" : surface1
    readonly property color chatTooltipBackground: highContrast ? surface1 : dark ? "#292929" : "#ffffff"
    readonly property color chatTooltipBorder: highContrast ? line : dark ? "#525252" : "#c8c8cc"
    readonly property color chatTooltipText: appText
    readonly property color profileDialogShadow: highContrast ? Qt.rgba(0, 0, 0, 0.7) : dark ? Qt.rgba(0, 0, 0, 0.42) : Qt.rgba(0, 0, 0, 0.18)
    readonly property real profileDialogShadowBlur: 0.72
    readonly property real profileDialogShadowOffset: 8
    readonly property color linkedinBrand: "#0a66c2"
    readonly property color calendarPopoverBackground: highContrast ? surface1 : dark ? "#1f1f1f" : "#ffffff"
    // CalendarEventPopover mirrors the React/Tailwind h-1 + rounded-xl panel.
    readonly property real calendarPopoverRadius: 12
    readonly property real calendarPopoverAccentHeight: 4
    readonly property int calendarPopoverTitleSize: 19
    readonly property int calendarPopoverTitleLineHeight: 24
    readonly property int calendarPopoverBodyLineHeight: 20
    readonly property int calendarPopoverMetaSize: 12
    readonly property int calendarPopoverMetaLineHeight: 16
    readonly property int calendarPopoverControlHeight: 36
    readonly property int calendarPopoverControlRadius: 6
    readonly property int calendarPopoverCheckboxSize: 14
    readonly property color calendarOverflowBackground: highContrast ? surface1 : dark ? "#141414" : "#f0f0f0"
    readonly property color calendarOverflowHoverBackground: highContrast ? surface2 : Qt.alpha(calendarOverflowBackground, dark ? 0.84 : 0.9)
    readonly property color calendarEventBusy: highContrast ? brandBright : dark ? "#7778df" : "#5b5fc7"
    readonly property color calendarEventTentative: highContrast ? brandBright : dark ? "#7778df" : "#5b5fc7"
    readonly property color calendarEventOutOfOffice: highContrast ? appText : dark ? "#d22cae" : "#bb258f"
    readonly property color calendarEventUnknown: highContrast ? appText : dark ? "#777784" : "#777784"
    readonly property color calendarEventBusyFill: highContrast ? surface2 : dark ? "#37365c" : "#dcdcff"
    readonly property color calendarEventTentativeFill: highContrast ? surface2 : dark ? "#2e294a" : "#ece6fa"
    readonly property color calendarEventOutOfOfficeFill: highContrast ? surface2 : dark ? "#343253" : "#e3e1f7"
    readonly property color calendarEventFreeFill: highContrast ? surface1 : dark ? "#28243b" : "#f3eefb"
    readonly property color calendarEventWorkingElsewhereFill: highContrast ? surface2 : dark ? "#302d56" : "#e8e4ff"
    readonly property color calendarEventUnknownFill: highContrast ? surface2 : dark ? "#262334" : "#f0edf6"
    readonly property color chatList: highContrast ? (dark ? "#000000" : "#ffffff") : variant === "classic" ? (dark ? "#252525" : "#eaeaea") : dark ? "#242421" : "#f0f0fa"
    readonly property color chatListHeaderBackground: highContrast ? surface1 : variant === "classic" ? chatList : dark ? "#232322" : chatList
    readonly property color chatListDividerColor: highContrast ? line : dark ? "#4d4d4d" : "#d5d3d4"
    readonly property color windowTitlebarMaterial: highContrast ? surface1 : variant === "classic" ? surface0 : dark ? "#302E30" : "#f5f5f5"
    readonly property color appRailMaterial: highContrast ? surface1 : variant === "classic" ? surface0 : dark ? "#302E30" : "#f5f5f5"
    readonly property color mentionCardBackground: highContrast ? surface1 : dark ? "#242424" : "#f0f0fa"
    readonly property color chatEventText: highContrast ? muted : dark ? "#adadad" : "#6e6e6e"
    readonly property color chatRowSelected: highContrast ? surface2 : variant === "classic" ? (dark ? "#303030" : "#dcdcdc") : dark ? "#242424" : "#e8e8ec"
    readonly property color chatRowHoverBorder: highContrast ? line : dark ? "#39393A" : "#c8c8cc"
    readonly property color chatRowRead: highContrast ? muted : dark ? "#ADADAD" : "#5f5f5f"
    readonly property color chatRowUnread: highContrast ? appText : dark ? "#FFFFFF" : "#202020"
    // Chat list semantic tokens. Components consume these so theme changes stay runtime reactive.
    readonly property color chatListBackground: chatList
    readonly property color chatItemBackground: "transparent"
    readonly property color chatItemHoverBackground: "transparent"
    readonly property color chatItemSelectedBackground: chatRowSelected
    readonly property color chatItemSelectedHoverBackground: chatRowSelected
    readonly property color chatItemHoverBorder: chatRowHoverBorder
    readonly property color chatItemPrimaryText: chatRowRead
    readonly property color chatItemUnreadText: chatRowUnread
    readonly property color chatItemSecondaryText: chatRowRead
    readonly property color chatItemUnreadIndicator: "#5051B2"
    readonly property color chatTypingIndicator: "#5051B2"
    readonly property color meetingActiveIndicator: brandBright
    readonly property color sectionHeaderText: muted
    readonly property color chatPresenceAvailable: presenceOnlineBackground
    readonly property color chatPresenceBusy: presenceBusyBackground
    readonly property color chatPresenceDnd: presenceDndBackground
    readonly property color chatPresenceAway: presenceAwayBackground
    readonly property color chatPresenceOffline: presenceOfflineBackground
    readonly property color chatPresenceUnknown: presenceUnknownBackground
    readonly property color chatPresenceOfflineBadgeBackground: presenceOfflineBadgeBackground
    readonly property color chatPresenceOofBackground: presenceOofBackground
    readonly property color chatPresenceSymbolInk: presenceSymbolInk
    readonly property color chatPresenceOnAccent: textOnAccent
    readonly property int chatPresenceAvatarBadgeSize: 10
    readonly property int chatPresenceProfileBadgeSize: 20
    readonly property int chatPresenceBadgeBorderWidth: 2
    // React ChatRow has 48px min-height plus vertical padding/border, then the
    // enclosing ChatSectionsList row adds 2px. Keep the same effective 53px pitch.
    readonly property int chatItemHeight: 51
    readonly property int chatAvatarSize: 34
    readonly property int chatItemColumnGap: 10
    readonly property int chatItemRadius: 8
    readonly property int chatSectionHeaderHeight: 32
    readonly property int chatListRowGap: 2
    readonly property int chatListSectionGap: 6
    readonly property int chatListViewportTopSpacing: 8
    readonly property int chatListSectionTopSpacing: 12
    readonly property int chatAnimationDuration: 200
    readonly property color chatMessageSender: highContrast ? muted : dark ? "#ADADAD" : "#5f5f5f"
    readonly property color chromePanel: highContrast ? surface1 : variant === "classic" ? surface0 : dark ? "#302E30" : "#f5f5f5"
    readonly property color chatMenuBackground: highContrast ? surface1 : variant === "classic" ? surface1 : dark ? "#292929" : "#ffffff"
    readonly property color chatPinnedBackground: highContrast ? surface1 : variant === "classic" ? surface1 : dark ? "#242424" : "#f5f5f5"
    readonly property color chatPinnedBorder: highContrast ? line : variant === "classic" ? line : dark ? "#3d3d3d" : "#d5d5d5"
    readonly property color chatPinnedText: highContrast ? appText : variant === "classic" ? appText : dark ? "#d6d6d6" : "#424242"
    readonly property color composerBg: highContrast ? surface1 : variant === "classic" ? surface1 : dark ? "#292929" : "#f5f5f5"
    readonly property color appText: highContrast ? (dark ? "#ffffff" : "#000000") : dark ? "#e4e1e7" : "#1f1f1f"
    readonly property color muted: highContrast ? (dark ? "#ffffff" : "#000000") : dark ? "#a4a2ae" : "#5c5b66"
    readonly property color muted2: highContrast ? (dark ? "#ffffff" : "#000000") : dark ? "#777784" : "#777684"
    readonly property color line: highContrast ? (dark ? "#ffffff" : "#000000") : dark ? "#383842" : "#d5d3d4"
    readonly property color lineSoft: highContrast ? line : dark ? Qt.rgba(1, 1, 1, 0.08) : Qt.rgba(0, 0, 0, 0.08)
    readonly property color brand: highContrast ? (dark ? "#ffff00" : "#0000aa") : "#5b5fc7"
    readonly property color brandHover: highContrast ? brand : dark ? "#6264a7" : "#6264a7"
    readonly property color brandPressed: highContrast ? brand : dark ? "#4f52b2" : "#4f52b2"
    readonly property color brandBright: highContrast ? (dark ? "#ffff00" : "#0000aa") : dark ? "#aeb0ff" : "#4246ad"
    readonly property color chatMention: highContrast ? brandBright : dark ? "#9399F7" : "#4246ad"
    readonly property color brandWash: highContrast ? surface2 : dark ? Qt.rgba(0.3568627450980392, 0.37254901960784315, 0.7803921568627451, 0.18) : Qt.rgba(0.3568627450980392, 0.37254901960784315, 0.7803921568627451, 0.12)
    readonly property color startupCanvas: highContrast ? surface1 : variant === "classic" ? surface1 : dark ? "#17171B" : "#F7F7FB"
    readonly property color startupCanvas2: highContrast ? surface2 : variant === "classic" ? surface2 : dark ? "#1D1C22" : "#F0EFF8"
    readonly property color startupHeader: highContrast ? surface2 : variant === "classic" ? surface0 : dark ? "#252428" : "#F0EFF5"
    readonly property color startupGlow: dark ? Qt.rgba(0.3568627450980392, 0.37254901960784315, 0.7803921568627451, 0.17) : Qt.rgba(0.3568627450980392, 0.37254901960784315, 0.7803921568627451, 0.12)
    readonly property color startupIconShadow: dark ? Qt.rgba(0.3568627450980392, 0.37254901960784315, 0.7803921568627451, 0.2) : Qt.rgba(0.3568627450980392, 0.37254901960784315, 0.7803921568627451, 0.15)
    readonly property color startupButtonShadow: dark ? Qt.rgba(0.3568627450980392, 0.37254901960784315, 0.7803921568627451, 0.24) : Qt.rgba(0.3568627450980392, 0.37254901960784315, 0.7803921568627451, 0.2)
    readonly property color meetingPreviewStart: highContrast ? surface1 : dark ? "#34314a" : "#e7e5f2"
    readonly property color meetingPreviewEnd: highContrast ? surface2 : dark ? "#21212a" : "#dcdce8"
    readonly property color meetingParticipantLabelBackground: highContrast ? surface1 : dark ? "#b0000000" : "#d9ffffff"
    readonly property color startupLavender: highContrast ? surface2 : dark ? "#29292E" : "#E7E7F1"
    readonly property color startupTrack: highContrast ? line : dark ? "#303038" : "#E0DFEC"
    readonly property color startupBrand: brand
    readonly property color startupBrandSoft: brandBright
    readonly property color startupBrandHover: brandHover
    readonly property color startupInk: appText
    readonly property color startupMuted: muted
    readonly property color startupFootnote: muted2
    readonly property color startupDanger: highContrast ? appText : dark ? "#FF9CA6" : "#A92735"
    readonly property color startupOnBrand: textOnAccent
    readonly property color startupFocus: brandBright
    readonly property color startupOrb: dark ? Qt.rgba(0.3568627450980392, 0.37254901960784315, 0.7803921568627451, 0.16) : Qt.rgba(0.3568627450980392, 0.37254901960784315, 0.7803921568627451, 0.12)
    readonly property color startupOrbSoft: dark ? Qt.rgba(0.3568627450980392, 0.37254901960784315, 0.7803921568627451, 0.08) : Qt.rgba(0.3568627450980392, 0.37254901960784315, 0.7803921568627451, 0.06)
    readonly property color accentDeep: highContrast ? surface2 : variant === "classic" ? surface1 : dark ? "#161626" : "#e4e5f0"
    readonly property color messageIncoming: highContrast ? surface1 : variant === "classic" ? (dark ? "#292929" : "#ffffff") : dark ? "#292929" : "#f0f0fa"
    readonly property color messageIncomingText: highContrast ? appText : dark ? "#FFFFFF" : "#1f1f1f"
    readonly property color messageOutgoing: highContrast ? surface2 : variant === "classic" ? (dark ? "#3c3c3c" : "#e5e5e5") : dark ? "#2B2B40" : "#e4e5f0"
    readonly property color messageOutgoingText: highContrast ? appText : dark ? "#ffffff" : "#1f1f1f"
    readonly property color linkColor: highContrast ? brandBright : dark ? "#7F85F5" : "#4246ad"
    readonly property color messageOutgoingLink: highContrast ? brandBright : dark ? "#7F85F5" : "#4b4eab"
    readonly property color messageQuoteAccent: highContrast ? appText : dark ? "#757575" : "#757575"
    readonly property color messageQuoteBackground: highContrast ? surface1 : dark ? "#242424" : "#ffffff"
    readonly property color messageQuoteBorder: highContrast ? line : dark ? "#3D3D3D" : "#d5d5d5"
    readonly property color reactionFace: dark ? "#f5c542" : "#f5c542"
    readonly property color reactionInk: dark ? "#46321f" : "#46321f"
    readonly property color reactionTear: dark ? "#3b9ad9" : "#3b9ad9"
    readonly property color reactionHeart: dark ? "#e34b63" : "#e34b63"
    readonly property color accentLight: dark ? "#494c88" : "#7478d7"
    readonly property color good: highContrast ? appText : dark ? "#35d07f" : "#16834b"
    readonly property color danger: highContrast ? appText : dark ? "#f26b78" : "#ba1a1a"
    readonly property color warning: highContrast ? appText : dark ? "#f3b24d" : "#996500"
    readonly property color goodSubtle: highContrast ? surface2 : dark ? Qt.rgba(0.20784313725490197, 0.8156862745098039, 0.4980392156862745, 0.08) : Qt.rgba(0.08627450980392157, 0.5137254901960784, 0.29411764705882354, 0.08)
    readonly property color goodBorder: highContrast ? line : dark ? Qt.rgba(0.20784313725490197, 0.8156862745098039, 0.4980392156862745, 0.3) : Qt.rgba(0.08627450980392157, 0.5137254901960784, 0.29411764705882354, 0.3)
    readonly property color warningSubtle: highContrast ? surface2 : dark ? Qt.rgba(0.9529411764705882, 0.6980392156862745, 0.30196078431372547, 0.07) : Qt.rgba(0.6, 0.396078431372549, 0, 0.08)
    readonly property color warningBorder: highContrast ? line : dark ? Qt.rgba(0.9529411764705882, 0.6980392156862745, 0.30196078431372547, 0.22) : Qt.rgba(0.6, 0.396078431372549, 0, 0.24)
    readonly property color warningText: highContrast ? appText : dark ? "#f0c879" : "#795000"
    readonly property color dangerSubtle: highContrast ? surface2 : dark ? Qt.rgba(0.9490196078431372, 0.4196078431372549, 0.47058823529411764, 0.08) : Qt.rgba(0.7294117647058823, 0.10196078431372549, 0.10196078431372549, 0.07)
    readonly property color dangerBorder: highContrast ? line : dark ? Qt.rgba(0.9490196078431372, 0.4196078431372549, 0.47058823529411764, 0.25) : Qt.rgba(0.7294117647058823, 0.10196078431372549, 0.10196078431372549, 0.24)
    readonly property color brandBorder: highContrast ? line : dark ? Qt.rgba(0.3568627450980392, 0.37254901960784315, 0.7803921568627451, 0.38) : Qt.rgba(0.3568627450980392, 0.37254901960784315, 0.7803921568627451, 0.35)
    readonly property color overlaySoft: dark ? Qt.rgba(0.03137254901960784, 0.03137254901960784, 0.0392156862745098, 0.4) : Qt.rgba(0.09411764705882353, 0.09411764705882353, 0.10980392156862745, 0.32)
    readonly property color shadowColor: dark ? Qt.rgba(0, 0, 0, 0.3) : Qt.rgba(0, 0, 0, 0.18)
    readonly property color authBannerBg: highContrast ? surface1 : dark ? "#3b080d" : "#fff0f1"
    readonly property color authBannerBorder: highContrast ? line : dark ? "#8f1c26" : "#c62836"
    readonly property color authBannerFg: highContrast ? appText : dark ? "#fff5f5" : "#421015"
    readonly property color authBannerMuted: highContrast ? appText : dark ? "#e6bfc2" : "#6f252c"
    readonly property color authBannerIcon: highContrast ? appText : dark ? "#f2838b" : "#b51f2c"
    readonly property color authBannerButtonBg: highContrast ? surface2 : dark ? "#29282b" : "#ffffff"
    readonly property color authBannerButtonBorder: highContrast ? line : dark ? "#656065" : "#b9a3a5"
    readonly property color authBannerButtonFg: highContrast ? appText : dark ? "#ffffff" : "#2d1114"
    readonly property color authBannerButtonHover: highContrast ? surface3 : dark ? "#343236" : "#f6dfe1"
    readonly property color authBannerFocus: highContrast ? brandBright : dark ? "#ffffff" : "#8f1c26"
    readonly property color windowControlsDesktopBackground: dark ? "#c42b1c" : "#c42b1c"
    readonly property color globalSearchBackground: highContrast ? surface1 : dark ? "#19191d" : "#f0f0fa"
    readonly property color topProfileBackground: dark ? "#686ee3" : "#5b5fc7"
    readonly property color presenceOnlineBackground: dark ? "#21bd78" : "#16834b"
    readonly property color presenceBusyBackground: dark ? "#c5101f" : "#c5101f"
    readonly property color presenceDndBackground: dark ? "#ed586b" : "#ba1a1a"
    readonly property color presenceAwayBackground: dark ? "#f1ae36" : "#996500"
    readonly property color presenceOfflineBackground: dark ? "#77777d" : "#777684"
    readonly property color presenceOfflineBadgeBackground: highContrast ? surface1 : dark ? "#242421" : "#f0f0fa"
    readonly property color presenceUnknownBackground: dark ? "#77777d" : "#777684"
    readonly property color presenceOofBackground: dark ? "#9180e8" : "#7156c5"
    readonly property color presenceSymbolInk: dark ? "#242421" : "#242421"
    readonly property color railIcon: dark ? "#b8b8b8" : "#616161"
    readonly property color railLinkHoverBackground: highContrast ? surface2 : dark ? Qt.rgba(1, 1, 1, 0.04) : Qt.rgba(0, 0, 0, 0.08)
    readonly property color railNoticeBackground: dark ? "#ff6476" : "#ba1a1a"
    readonly property color chatSearchBackground: highContrast ? surface1 : dark ? "#19191d" : "#f0f0fa"
    readonly property color messageReactionPickerBoxShadow: dark ? Qt.rgba(0, 0, 0, 0.3) : Qt.rgba(0, 0, 0, 0.18)
    readonly property color messageChangeDialogBackdropBackground: highContrast ? surface2 : dark ? Qt.rgba(0.03137254901960784, 0.03137254901960784, 0.0392156862745098, 0.68) : Qt.rgba(0.09411764705882353, 0.09411764705882353, 0.10980392156862745, 0.48)
    readonly property color summaryIconBorder: highContrast ? line : dark ? Qt.rgba(0.20784313725490197, 0.8156862745098039, 0.4980392156862745, 0.3) : Qt.rgba(0.08627450980392157, 0.5137254901960784, 0.29411764705882354, 0.3)
    readonly property color summaryIconBackground: highContrast ? surface2 : dark ? Qt.rgba(0.20784313725490197, 0.8156862745098039, 0.4980392156862745, 0.08) : Qt.rgba(0.08627450980392157, 0.5137254901960784, 0.29411764705882354, 0.08)
    readonly property color weekDayHeadDayTodayBackground: highContrast ? surface2 : dark ? Qt.rgba(0.3568627450980392, 0.37254901960784315, 0.7803921568627451, 0.12) : Qt.rgba(0.3568627450980392, 0.37254901960784315, 0.7803921568627451, 0.12)
    readonly property color dayColumnTodayBackground: highContrast ? surface2 : dark ? "#1c1c23" : "#f0f0fa"
    readonly property color monthGridBackground: highContrast ? surface2 : dark ? "#363646" : "#e5e2e1"
    readonly property color upNextTitleColor: dark ? "#ff9b9b" : "#ba1a1a"
    readonly property color nextEventDotBackground: dark ? "#ff989b" : "#ba1a1a"
    readonly property color nextEventFooterBackground: highContrast ? surface1 : dark ? "#242428" : "#f0f0fa"
    readonly property color presenceTextBusyColor: dark ? "#ff939b" : "#ba1a1a"
    readonly property color cameraPreviewBorder: highContrast ? line : dark ? "#4b4b53" : "#d5d3d4"
    readonly property color cameraPreviewBackground: dark ? "#51433e" : "#e5e2e1"
    readonly property color cameraPreviewBackground2: dark ? "#282328" : "#f0f0fa"
    readonly property color cameraPreviewBackground3: dark ? "#1b1a20" : "#ffffff"
    readonly property color cameraPreviewBoxShadow: dark ? Qt.rgba(1, 1, 1, 0.025) : Qt.rgba(0, 0, 0, 0.18)
    readonly property color cameraPreviewBeforeBackground: dark ? Qt.rgba(0.0784313725490196, 0.0784313725490196, 0.09411764705882353, 0.4) : Qt.rgba(0.09411764705882353, 0.09411764705882353, 0.10980392156862745, 0.32)
    readonly property color cameraPreviewBeforeBackground2: dark ? Qt.rgba(0.0784313725490196, 0.0784313725490196, 0.09411764705882353, 0.64) : Qt.rgba(0.09411764705882353, 0.09411764705882353, 0.10980392156862745, 0.48)
    readonly property color cameraPreviewAfterBackground: dark ? "#262b3a" : Qt.rgba(0.3568627450980392, 0.37254901960784315, 0.7803921568627451, 0.12)
    readonly property color cameraPreviewAfterBackground2: dark ? "#39303a" : "#e5e2e1"
    readonly property color mockCameraPersonBackground: dark ? "#b68568" : "#b68568"
    readonly property color mockCameraPersonBackground2: dark ? "#283148" : "#5b5fc7"
    readonly property color mockCameraPersonTextShadow: dark ? Qt.rgba(0, 0, 0, 0.6) : Qt.rgba(0, 0, 0, 0.18)
    readonly property color mockCameraPersonColor: dark ? "#dedbe4" : "#1f1f1f"
    readonly property color cameraDisabledBackground: highContrast ? surface1 : dark ? "#18181d" : "#f0f0fa"
    readonly property color cameraDeviceBadgeBackground: highContrast ? surface1 : dark ? Qt.rgba(0.13333333333333333, 0.13333333333333333, 0.14901960784313725, 0.88) : "#ffffff"
    readonly property color deviceToggleBackground: highContrast ? surface2 : dark ? Qt.rgba(0.1411764705882353, 0.1411764705882353, 0.1568627450980392, 0.92) : "#f0f0fa"
    readonly property color previewHintsColor: highContrast ? appText : dark ? "#39d281" : "#16834b"
    readonly property color settingsCardBoxShadow: dark ? Qt.rgba(0, 0, 0, 0.12) : Qt.rgba(0, 0, 0, 0.18)
    readonly property color audioOptionHoverBorderColor: highContrast ? brandBright : dark ? "#5555a6" : "#5b5fc7"
    readonly property color prejoinFooterColor: highContrast ? surface1 : variant === "classic" ? surface0 : dark ? "#141416" : "#f5f5f5"
    readonly property color liveMeetingBg: highContrast ? surface1 : variant === "classic" ? appBg : dark ? "#19191d" : "#ebebeb"
    readonly property color recordingIndicatorBackground: dark ? "#ff6b72" : "#ba1a1a"
    readonly property color recordingIndicatorColor: dark ? "#ffb1b5" : "#ba1a1a"
    readonly property color liveIconToggleMutedBackground: highContrast ? surface2 : dark ? Qt.rgba(0.9490196078431372, 0.4196078431372549, 0.47058823529411764, 0.1) : Qt.rgba(0.7294117647058823, 0.10196078431372549, 0.10196078431372549, 0.07)
    readonly property color leaveButtonColor: highContrast ? appText : dark ? "#351114" : "#ffffff"
    readonly property color leaveButtonBackground: highContrast ? brand : dark ? "#ff969b" : "#ba1a1a"
    readonly property color shareStripBackground: highContrast ? surface1 : dark ? "#202024" : "#ffffff"
    readonly property color sharedCodePanelBackground: highContrast ? surface1 : dark ? "#17171a" : "#f0f0fa"
    readonly property color sharedCodePanelColor: highContrast ? appText : dark ? "#aaffb4" : "#16834b"
    readonly property color terminalPanelBorder: highContrast ? line : dark ? "#45444b" : "#d5d3d4"
    readonly property color terminalPanelBackground: highContrast ? surface1 : dark ? "#1c1c20" : "#f0f0fa"
    readonly property color terminalPanelColor: highContrast ? appText : dark ? "#62dc8c" : "#16834b"
    readonly property color metricsPanelColor: highContrast ? appText : dark ? "#9af0ad" : "#16834b"
    readonly property color metricsPanelBackground: highContrast ? surface2 : dark ? "#17482d" : Qt.rgba(0.08627450980392157, 0.5137254901960784, 0.29411764705882354, 0.08)
    readonly property color latencyCardBackground: highContrast ? surface1 : dark ? "#26262b" : "#f0f0fa"
    readonly property color chartStroke: dark ? "#9c99ff" : "#5b5fc7"
    readonly property color metricTilesBackground: highContrast ? surface1 : dark ? "#26262b" : "#f0f0fa"
    readonly property color speakerCardBackground: highContrast ? surface1 : dark ? "#26262b" : "#f0f0fa"
    readonly property color meetingChatLineBackground: highContrast ? surface1 : dark ? "#17171a" : "#f0f0fa"
    readonly property color meetingChatComposeBackground: highContrast ? surface1 : dark ? "#242428" : "#ffffff"
    readonly property color participantTileBackground: highContrast ? surface1 : dark ? "#28282d" : "#f0f0fa"
    readonly property color participantSceneBackground: dark ? "#62524a" : "#e5e2e1"
    readonly property color participantSceneBackground2: dark ? "#32313a" : "#f0f0fa"
    readonly property color participantSceneBackground3: dark ? "#202026" : "#ffffff"
    readonly property color participantSceneBorder: dark ? Qt.rgba(1, 1, 1, 0.5) : "#d5d3d4"
    readonly property color participantSceneBoxShadow: dark ? Qt.rgba(0, 0, 0, 0.35) : Qt.rgba(0, 0, 0, 0.18)
    readonly property color participant1Background: dark ? "#574438" : "#e5e2e1"
    readonly property color participant1Background2: dark ? "#30353a" : "#f0f0fa"
    readonly property color participant1Background3: dark ? "#1c2129" : "#ffffff"
    readonly property color participant2Background: dark ? "#6e4f40" : "#e5e2e1"
    readonly property color participant2Background2: dark ? "#30303a" : "#f0f0fa"
    readonly property color participant2Background3: dark ? "#191b22" : "#ffffff"
    readonly property color participant3Background: dark ? "#24242a" : "#f0f0fa"
    readonly property color participant4Background: dark ? "#806958" : "#e5e2e1"
    readonly property color participant4Background2: dark ? "#3c363b" : "#f0f0fa"
    readonly property color participant4Background3: dark ? "#1f2025" : "#ffffff"
    readonly property color cameraGlowBackground: dark ? Qt.rgba(0.3568627450980392, 0.37254901960784315, 0.7803921568627451, 0.12) : Qt.rgba(0.3568627450980392, 0.37254901960784315, 0.7803921568627451, 0.12)
    readonly property color meetingControlsBorderColor: highContrast ? line : dark ? Qt.rgba(0.9490196078431372, 0.4196078431372549, 0.47058823529411764, 0.35) : Qt.rgba(0.7294117647058823, 0.10196078431372549, 0.10196078431372549, 0.24)
    readonly property color meetingControlsBackground: highContrast ? surface2 : dark ? Qt.rgba(0.9490196078431372, 0.4196078431372549, 0.47058823529411764, 0.1) : Qt.rgba(0.7294117647058823, 0.10196078431372549, 0.10196078431372549, 0.07)
    readonly property color meetingControlsColor: highContrast ? appText : dark ? "#301216" : "#ba1a1a"
    readonly property color authScreenBackground: highContrast ? surface2 : dark ? Qt.rgba(0.28627450980392155, 0.2980392156862745, 0.5333333333333333, 0.16) : Qt.rgba(0.3568627450980392, 0.37254901960784315, 0.7803921568627451, 0.12)
    readonly property color authIssueBorder: highContrast ? line : dark ? Qt.rgba(0.9490196078431372, 0.4196078431372549, 0.47058823529411764, 0.25) : Qt.rgba(0.7294117647058823, 0.10196078431372549, 0.10196078431372549, 0.24)
    readonly property color authIssueColor: highContrast ? appText : dark ? "#ff9ca6" : "#ba1a1a"
    readonly property color authIssueBackground: highContrast ? surface2 : dark ? Qt.rgba(0.9490196078431372, 0.4196078431372549, 0.47058823529411764, 0.08) : Qt.rgba(0.7294117647058823, 0.10196078431372549, 0.10196078431372549, 0.07)
    readonly property color chatStatusBannerBorderBottom: highContrast ? line : dark ? Qt.rgba(0.9529411764705882, 0.6980392156862745, 0.30196078431372547, 0.22) : Qt.rgba(0.6, 0.396078431372549, 0, 0.24)
    readonly property color chatStatusBannerColor: highContrast ? appText : dark ? "#f0c879" : "#795000"
    readonly property color chatStatusBannerBackground: highContrast ? surface2 : dark ? Qt.rgba(0.9529411764705882, 0.6980392156862745, 0.30196078431372547, 0.07) : Qt.rgba(0.6, 0.396078431372549, 0, 0.08)
    readonly property color messageMetaColor: highContrast ? muted : dark ? "#c0bdc7" : "#5c5b66"
    readonly property color chatMembersBackdropBackground: dark ? Qt.rgba(0.03137254901960784, 0.03137254901960784, 0.0392156862745098, 0.68) : Qt.rgba(0.09411764705882353, 0.09411764705882353, 0.10980392156862745, 0.48)
    readonly property color chatMembersDialogBoxShadow: dark ? Qt.rgba(0, 0, 0, 0.42) : Qt.rgba(0, 0, 0, 0.18)
    readonly property color newChatErrorBorder: highContrast ? line : dark ? Qt.rgba(0.9490196078431372, 0.4196078431372549, 0.47058823529411764, 0.25) : Qt.rgba(0.7294117647058823, 0.10196078431372549, 0.10196078431372549, 0.24)
    readonly property color newChatErrorColor: highContrast ? appText : dark ? "#ff9ca6" : "#ba1a1a"
    readonly property color newChatErrorBackground: highContrast ? surface2 : dark ? Qt.rgba(0.9490196078431372, 0.4196078431372549, 0.47058823529411764, 0.08) : Qt.rgba(0.7294117647058823, 0.10196078431372549, 0.10196078431372549, 0.07)
    readonly property color teamTreeTeamHoverBackground: highContrast ? surface2 : dark ? Qt.rgba(1, 1, 1, 0.045) : Qt.rgba(0, 0, 0, 0.08)
    readonly property color teamChannelRowHoverBackground: highContrast ? surface2 : dark ? Qt.rgba(1, 1, 1, 0.04) : Qt.rgba(0, 0, 0, 0.08)
    readonly property color channelMessageAvatarBackground: dark ? "#0876a5" : "#0876a5"
    readonly property color channelThreadAvatarBackground: dark ? "#0876a5" : "#0876a5"
    readonly property color divider: highContrast ? line : dark ? "#393839" : "#d5d3d4"
    readonly property color textOnAccent: highContrast ? (dark ? "#000000" : "#ffffff") : "#ffffff"
    readonly property color overlayModal: dark ? Qt.rgba(0.03137254901960784, 0.03137254901960784, 0.0392156862745098, 0.68) : Qt.rgba(0.09411764705882353, 0.09411764705882353, 0.10980392156862745, 0.48)
    readonly property color overlayImage: dark ? Qt.rgba(0.03137254901960784, 0.03137254901960784, 0.0392156862745098, 0.8) : Qt.rgba(0.09411764705882353, 0.09411764705882353, 0.10980392156862745, 0.8)
    readonly property color avatarViolet: dark ? "#5b5fc7" : "#5b5fc7"
    readonly property color avatarTeal: dark ? "#00a887" : "#00a887"
    readonly property color avatarCoral: dark ? "#b85b4c" : "#b85b4c"
    readonly property color avatarBlue: dark ? "#0876a5" : "#0876a5"
    readonly property color avatarAmber: dark ? "#c86f00" : "#c86f00"
    readonly property color avatarPurple: dark ? "#7858ba" : "#7858ba"
    readonly property color avatarGreen: dark ? "#008f6b" : "#008f6b"
    readonly property color avatarSlate: dark ? "#64748b" : "#64748b"
    readonly property color avatarRose: dark ? "#c81045" : "#c81045"
    readonly property color avatarCyan: dark ? "#168bd2" : "#168bd2"
    readonly property color microsoftRed: dark ? "#f25022" : "#f25022"
    readonly property color microsoftGreen: dark ? "#7fba00" : "#7fba00"
    readonly property color microsoftBlue: dark ? "#00a4ef" : "#00a4ef"
    readonly property color microsoftYellow: dark ? "#ffb900" : "#ffb900"
}
