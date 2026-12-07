import type { Translation } from "../i18n-types";

export default {
    welcome: {
        title: "{worldName}에 오신 것을 환영합니다! 🚀",
        description:
            "이동하고, 다른 사람들과 채팅하고, 실시간으로 협업할 수 있는 가상 세계를 탐험할 준비를 하세요. 시작하는 데 도움이 되는 빠른 투어를 해봅시다!",
    },
    movement: {
        title: "이동하기",
        descriptionDesktop:
            "화살표 키 또는 WASD로 캐릭터를 이동할 수 있습니다. 마우스 오른쪽 버튼 클릭으로도 이동할 수 있습니다. 지금 이동해 보세요!",
        descriptionTouch: "지도를 탭하면 그곳으로 이동하고, 드래그하면 주변을 둘러볼 수 있습니다. 지금 이동해 보세요!",
        next: "다음",
    },
    communication: {
        title: "통신 버블",
        description:
            "다른 플레이어에게 가까이 가면 자동으로 통신 버블에 들어갑니다. 같은 버블의 다른 사람들과 채팅할 수 있습니다!",
    },
    lockBubble: {
        title: "대화 잠그기",
        description: "잠금 버튼을 클릭하여 다른 사람이 대화 버블에 참여하지 못하도록 합니다. 비공개 토론에 유용합니다!",
    },
    screenSharing: {
        title: "화면 공유하기",
        description: "대화 버블의 다른 사람들과 화면을 공유합니다. 프레젠테이션 및 협업에 완벽합니다!",
    },
    pictureInPicture: {
        title: "Picture in Picture",
        description:
            "Picture in Picture 모드를 사용하여 맵을 탐색하는 동안 화상 통화를 계속 볼 수 있습니다. 멀티태스킹에 좋습니다!",
    },
    complete: {
        title: "준비 완료! 🎉",
        description:
            "{worldName}의 기본 사항을 배웠습니다! 자유롭게 탐험하고, 새로운 사람들을 만나고, 즐기세요. 필요할 때는 메뉴에서 항상 도움말에 액세스할 수 있습니다.",
    },
    tips: {
        label: "팁",
        next: "다음",
        previous: "이전",
        gotIt: "확인",
        close: "닫기",
        stopShowing: "팁 그만 보기",
        restartTutorial: "튜토리얼 다시 시작",
        showMe: "보여 주세요",
        notNow: "나중에",
    },
    help: {
        inConversation: "대화 중에 사용할 수 있습니다",
        inMapEditor: "맵 편집기에서 사용할 수 있습니다",
        inUserList: "사용자 목록에서 사용할 수 있습니다",
        inChat: "채팅에서 사용할 수 있습니다",
        inWokaMenu: "지도에서 누군가를 클릭하면 사용할 수 있습니다",
        notHere: "지금 여기에서는 사용할 수 없습니다",
        remindMe: "알림 받기",
        showTips: "팁 자동으로 보기",
        groups: {
            world: "이 월드",
            tutorial: "첫 방문",
            announcement: "새로운 기능",
            conversation: "대화",
            chat: "채팅",
            presence: "상태와 표현",
            mapEditor: "맵 에디터",
            navigation: "사람과 장소 찾기",
            worldAdmin: "월드 관리 도구",
            app: "앱 및 설정",
        },
        unseen: "새 항목 {count}개",
    },
    releaseNotes: {
        title: "WorkAdventure {version}의 새로운 기능",
    },
    mapEditorTour: {
        title: "맵 편집기로 가구 배치하기",
        openMenu: {
            title: "나만의 공간으로 꾸미기",
            text: "이 맵을 편집할 수 있습니다. **{menu}** 메뉴를 열어 시작하세요.",
        },
        openEditor: "**{editor}**을(를) 클릭하세요.",
        placeObject: {
            title: "가구 배치하기",
            text: "이 목록에서 오브젝트를 선택한 다음 맵을 클릭해 배치하세요.",
            move: "지도를 둘러보려면 마우스 가운데 버튼으로 드래그하거나, <kbd>{space}</kbd>를 누른 채로 클릭하고 드래그하세요.",
        },
    },
    conversation: {
        background: {
            title: "내 뒤에 보이는 것 숨기기",
            open: "이 화살표를 클릭하면 카메라 설정이 열립니다.",
            text: "**{background}**을(를) 클릭하여 배경을 흐리게 하거나 이미지로 바꾸세요.",
        },
        annotate: {
            title: "공유 화면에 그리기",
            text: "연필을 클릭하여 무언가를 가리키거나 그려 보세요. 대화 중인 모든 사람에게 실시간으로 보입니다.",
        },
        raiseHand: {
            title: "발언 요청하기",
            text: "이 버튼을 클릭하면 말을 끊지 않고 손을 들 수 있습니다. 다음이 누구 차례인지 모두에게 보입니다.",
            audience: "이 버튼을 클릭하여 손을 드세요. 발표자가 이를 보고 발언권을 줄 수 있습니다.",
        },
        invite: {
            title: "빠진 사람이 있나요?",
            open: "여기를 클릭하면 이 대화에 누가 있는지 볼 수 있습니다.",
            text: "**{invite}**을(를) 클릭하고 목록에서 사람을 선택하세요. 상대가 수락하면 내게로 걸어옵니다.",
        },
        recording: {
            title: "이 대화를 기록으로 남기기",
            text: "이 버튼을 클릭하여 녹화하세요. 녹화가 시작되었다는 알림이 모두에게 표시됩니다.",
        },
        follow: {
            title: "사람들을 안내하기",
            text: "이 버튼을 클릭하거나 {keys} 키를 누르세요. 수락한 사람은 나와 함께 걷습니다.",
            textWithoutKey: "이 버튼을 클릭하세요. 수락한 사람은 나와 함께 걷습니다.",
        },
    },
    mapEditor: {
        selectObject: {
            title: "오브젝트로 더 많은 일을",
            text: "지도에서 오브젝트를 클릭해 링크, 파일 또는 소리를 추가하세요.",
        },
        upload: {
            title: "나만의 이미지",
            text: "로고, 포스터, 사진을 지도에 올려 보세요. 이미지를 여기에 끌어다 놓거나 클릭해 선택하세요.",
        },
        link: {
            title: "지도에서 웹사이트 열기",
            text: "여기를 클릭하면 이 오브젝트나 영역에서 웹사이트나 문서를 열 수 있습니다. 공유 보드, 양식, 사내 인트라넷 등.",
        },
        file: {
            title: "문서 공유하기",
            text: "여기를 클릭하면 이 오브젝트나 영역에서 PDF나 이미지 같은 파일을 열 수 있습니다.",
        },
        sound: {
            title: "소리 추가하기",
            text: "여기를 클릭해 소리나 음악을 재생하세요.",
        },
        searchable: {
            title: "쉽게 찾기",
            text: "이 옵션을 켜면 **{explore}**에서 이름으로 이 오브젝트나 영역을 찾을 수 있습니다.",
        },
    },
    chat: {
        add: {
            title: "말 이상을 공유하세요",
            open: "여기를 클릭해 공유할 수 있는 다른 것을 확인하세요.",
            text: "파일을 보내거나, 투표를 시작하거나, 이 토론의 모든 사람과 공유 문서나 화이트보드를 여세요.",
            bubble: "파일을 보내거나, 투표를 시작하거나, 그룹의 질문을 모으거나, 여기 있는 모든 사람과 공유 문서나 화이트보드를 여세요.",
        },
        invitation: {
            title: "누군가 대화를 원해요",
            text: "이 사람이 메시지를 보내려고 합니다. **{accept}**을(를) 클릭하면 메시지를 읽고 답할 수 있으며, 이 대화는 채팅에 보관됩니다. 거절하려면 ✕를 클릭하세요.",
        },
        directMessage: {
            title: "누구에게나 메시지를",
            userList:
                "여기를 클릭해 이 사람과 대화를 시작하세요. 버블 채팅과 달리 이 대화는 보관되어, 나중에 두 사람 모두 채팅에서 다시 볼 수 있습니다.",
            wokaMenu:
                "**{sendMessage}**을(를) 클릭해 이 사람과 대화를 시작하세요. 버블 채팅과 달리 이 대화는 보관되어, 나중에 두 사람 모두 채팅에서 다시 볼 수 있습니다.",
        },
        createRoom: {
            title: "토론을 시작하세요",
            open: "여기를 클릭해 새 토론을 시작하세요.",
            text: "**{createRoom}**: 주제나 팀을 위한 공간으로, 버블 채팅과 달리 메시지가 보관됩니다. **{createFolder}**: 토론을 묶어 정리합니다.",
        },
        mute: {
            title: "알림이 너무 많나요?",
            open: "한 토론에서 알림이 많이 오고 있습니다. 여기를 클릭해 여세요.",
            panel: "여기를 클릭해 알림을 끄세요.",
            text: "**{mute}**을(를) 클릭하세요. 메시지는 그대로 남고 알림만 꺼집니다.",
        },
        inviteMembers: {
            title: "사람들을 초대하세요",
            open: "여기를 클릭해 이 토론에 누가 있는지 확인하세요.",
            text: "**{invite}**을(를) 클릭해 사람을 추가하세요.",
        },
        phone: {
            title: "휴대폰에서 메시지 확인",
            open: "채팅 설정을 여세요.",
            advanced: "**{advanced}**을(를) 클릭하면 채팅 서버 주소가 표시됩니다.",
            text: "휴대폰에 Element를 설치한 다음 이 서버에 로그인하세요. [전체 문서]({url})를 참고하세요.",
        },
    },
    navigation: {
        openMenu: "여기를 클릭해 **{menu}** 메뉴를 여세요.",
        talkTo: {
            title: "누군가를 만나러 가기",
            open: "상대 이름 옆의 ⋯를 클릭하세요.",
            text: "**{talkTo}**을(를) 누르면 그 사람에게 걸어갑니다. **{locate}**은(는) 그 사람이 어디 있는지 보여 줍니다.",
        },
        invite: {
            title: "누군가를 내게로 부르기",
            open: "이름을 클릭하면 맵에서 그 사람을 보고 메뉴를 열 수 있습니다.",
            text: "**{invite}**을(를) 클릭하세요. 상대에게 알림이 가고, 수락하면 내게로 걸어옵니다.",
        },
        walkToDesk: {
            title: "내 책상으로 돌아가기",
            text: "**{desk}**을(를) 클릭하거나 {keys} 키를 누르면 어디서든 내 책상으로 돌아갈 수 있습니다.",
            textWithoutKey: "**{desk}**을(를) 클릭하면 어디서든 내 책상으로 돌아갈 수 있습니다.",
        },
        shareLink: {
            title: "누군가를 내게로 데려오기",
            open: "**{share}**을(를) 클릭해 이 맵의 링크를 받으세요.",
            text: "링크를 복사하기 전에 이 옵션을 켜세요. 링크를 연 사람은 곧장 내게로 걸어옵니다.",
        },
        explorerSearch: {
            title: "장소 찾기",
            open: "여기를 클릭해 이 맵을 둘러보세요.",
            text: "방이나 오브젝트의 이름을 입력하면 맵에서 찾을 수 있습니다.",
        },
    },
    presence: {
        status: {
            title: "집중이 필요한가요?",
            open: "이 메뉴를 열어 상태를 변경하세요.",
            text: "**{doNotDisturb}**을(를) 클릭하세요. 이제 아무도 나와 대화를 시작할 수 없습니다!",
        },
        sayThink: {
            title: "말하기 또는 생각하기",
            open: "이 버튼을 클릭하여 Woka 위에 메시지를 쓰세요.",
            say: {
                title: "마이크 없이 말하기",
                text: "**{say}**을(를) 클릭하거나 <kbd>{enter}</kbd> 키를 누르고 입력하세요. 내 Woka를 볼 수 있는 모든 사람이 읽을 수 있습니다.",
            },
            think: {
                title: "생각 남기기",
                text: "**{think}**을(를) 클릭하거나 <kbd>{ctrl}</kbd> + <kbd>{enter}</kbd> 키를 누르세요. 생각은 이동할 때까지 머리 위에 남아 있습니다.",
            },
        },
        emotes: {
            title: "이모트로 반응하기",
            open: "이 버튼을 클릭하여 이모트를 확인하세요.",
            pick: "이모트를 골라 반응해 보세요. <kbd>{first}</kbd>~<kbd>{last}</kbd> 키로도 할 수 있습니다.",
            edit: "다른 이모트를 고르려면 **{edit}**을(를) 클릭하세요.",
        },
        companion: {
            title: "동반자와 함께하기",
            open: "고양이와 강아지를 좋아하세요? 이 메뉴를 열어 반려동물을 골라 보세요.",
            text: "**{companion}**을(를) 클릭하고 마음에 드는 동반자를 고르세요. 어디든 Woka를 따라다닙니다.",
        },
        woka: {
            title: "모습 바꾸기",
            open: "Woka의 모습은 언제든지 바꿀 수 있습니다. 이 메뉴를 열어 변경하세요.",
            text: "새로운 모습을 원할 때 언제든지 **{woka}**을(를) 클릭하세요.",
        },
    },
} satisfies Translation["onboarding"];
