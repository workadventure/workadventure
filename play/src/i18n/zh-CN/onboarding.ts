import type { Translation } from "../i18n-types";

export default {
    welcome: {
        title: "欢迎来到 {worldName}！ 🚀",
        description: "准备好探索一个虚拟世界，在这里你可以移动、与他人聊天并实时协作。让我们快速浏览一下，帮助您开始！",
    },
    movement: {
        title: "移动",
        descriptionDesktop: "使用方向键或 WASD 移动您的角色。您也可以右键点击来移动。现在试试移动吧！",
        descriptionTouch: "点击地图即可走到该处，拖动可以环顾四周。现在试试移动吧！",
        next: "下一步",
    },
    communication: {
        title: "通信气泡",
        description: "当您靠近其他玩家时，会自动进入通信气泡。您可以在同一个气泡中与其他玩家聊天！",
    },
    lockBubble: {
        title: "锁定您的对话",
        description: "点击锁定按钮以防止其他人加入您的对话气泡。这对私人讨论很有用！",
    },
    screenSharing: {
        title: "共享您的屏幕",
        description: "与对话气泡中的其他人共享您的屏幕。非常适合演示和协作！",
    },
    pictureInPicture: {
        title: "画中画",
        description: "使用画中画模式在导航地图时保持视频通话可见。非常适合多任务处理！",
    },
    complete: {
        title: "您已准备就绪！ 🎉",
        description:
            "您已经学习了 {worldName} 的基础知识！随时可以探索、结识新朋友并享受乐趣。如果需要，您随时可以从菜单访问帮助。",
    },
    tips: {
        label: "提示",
        next: "下一步",
        previous: "上一步",
        gotIt: "知道了",
        close: "关闭",
        stopShowing: "不再显示提示",
        restartTutorial: "重新开始教程",
        showMe: "带我看看",
        notNow: "以后再说",
    },
    help: {
        inConversation: "在对话中可用",
        inScreenShare: "在屏幕共享时可用",
        inMapEditor: "在地图编辑器中可用",
        inUserList: "在用户列表中可用",
        inChat: "在聊天中可用",
        inWokaMenu: "在地图上点击某人时可用",
        inMeetingBar: "共享屏幕时，在桌面应用的工具栏上",
        notHere: "此处暂不可用",
        remindMe: "提醒我",
        showTips: "自动显示提示",
        groups: {
            world: "本世界",
            tutorial: "首次访问",
            announcement: "新功能",
            conversation: "对话",
            chat: "聊天",
            presence: "状态与表情",
            mapEditor: "地图编辑器",
            navigation: "查找人员和地点",
            worldAdmin: "世界管理工具",
            app: "应用与设置",
        },
        unseen: "{count} 个新项目",
    },
    releaseNotes: {
        title: "WorkAdventure {version} 新功能",
    },
    mapEditorTour: {
        title: "使用地图编辑器摆放家具",
        openMenu: {
            title: "打造你的专属空间",
            text: "你可以修改这张地图。打开 **{menu}** 菜单开始吧。",
        },
        openEditor: "点击 **{editor}**。",
        placeObject: {
            title: "摆放家具",
            text: "从列表中选择一个物品，然后点击地图进行摆放。",
            move: "要浏览地图，请按住鼠标中键拖动，或按住 <kbd>{space}</kbd> 的同时点击并拖动。",
        },
    },
    conversation: {
        background: {
            title: "隐藏您身后的环境",
            open: "点击此箭头打开摄像头设置。",
            text: "点击 **{background}** 可虚化背景，或将其替换为图片。",
        },
        annotate: {
            title: "在共享屏幕上绘画",
            text: "点击铅笔，即可指出内容或绘画。对话中的所有人都能实时看到。",
        },
        desktopAnnotate: {
            title: "在共享内容上绘制",
            text: "点击铅笔即可在屏幕上指示或绘制，观看者会实时看到。仅适用于整个屏幕：如果你共享的是窗口，请在 **…** > **{switchShare}** 中选择一个屏幕。",
        },
        raiseHand: {
            title: "请求发言",
            text: "点击此按钮举手，不会打断他人。所有人都能看到接下来轮到谁。",
            audience: "点击此按钮举手。发言者会看到，并可以把发言权交给您。",
        },
        invite: {
            title: "还缺谁吗？",
            open: "点击此处查看谁在此对话中。",
            text: "点击 **{invite}**，并在列表中选择一个人。对方接受后，就会走到您身边。",
        },
        recording: {
            title: "为此对话留下记录",
            text: "点击此按钮进行录制。所有人都会收到录制已开始的提示。",
        },
        follow: {
            title: "带大家逛一逛",
            text: "点击此按钮，或按 {keys}。接受的人会跟您一起走。",
            textWithoutKey: "点击此按钮。接受的人会跟您一起走。",
        },
        resize: {
            title: "放大视频",
            text: "向下拖动此手柄，为视频留出更多空间。",
        },
    },
    mapEditor: {
        selectObject: {
            title: "物体还能做更多",
            text: "点击地图上的物体，为它添加链接、文件或声音。",
        },
        upload: {
            title: "您自己的图片",
            text: "把您的标志、海报或照片放到地图上：将图片拖放到这里，或点击选择一张。",
        },
        link: {
            title: "从地图打开网站",
            text: "点击这里，让此物体或区域打开一个网站或文档：共享白板、表单、您的内网。",
        },
        file: {
            title: "分享文档",
            text: "点击这里，让此物体或区域打开一个文件，例如 PDF 或图片。",
        },
        sound: {
            title: "添加声音",
            text: "点击这里播放声音或音乐。",
        },
        searchable: {
            title: "易于查找",
            text: "开启后，可在 **{explore}** 中按名称搜索到此物体或区域。",
        },
        areaTool: {
            title: "不只是装饰，还能打造场所",
            text: "点击这里，然后在地图上画一个区域，并选择其中发生什么：会议室、工位、安静角落……",
        },
        meetingRoom: {
            title: "会议室",
            open: "点击这里，把这个区域变成会议室：里面的所有人无论站在哪里，都会加入同一个会议。",
            name: "可以为会议室命名。处于两个不同区域、但会议室名称相同的人，会参加同一个会议。",
            options: "点击这里查看更多选项。",
            muted: "适用于参与者众多的大型会议室：加入的人默认关闭麦克风，不会打断发言人。",
        },
        desk: {
            title: "为团队准备工位",
            open: "点击这里，把它变成可以被某人拥有的工位。拥有工位后，它就成为您的起点。",
            claimMode: "**{dynamic}**：拥有允许标签的任何人都可以认领它。**{static}**：由您指定它的主人。",
        },
        silent: {
            title: "安静区域",
            open: "当有人在静音区域里时，没有人能在其中与其开始对话：大家来这里是为了专注。",
        },
        start: {
            title: "人们到达的地方",
            open: "点击这里，让人们到达这个区域。",
            type: "**{default}**：人们打开地图时到达这里。**{hash}**：只有通过以 **#** 加上此区域名称结尾的链接进入的人才会到达这里，例如您分享的链接或另一张地图的出口。",
            name: "这就是 **#** 后面的名称，也是其他地图出口中可选的名称。请使用唯一的名称，不要包含空格。",
        },
        exit: {
            title: "通往另一张地图的门",
            open: "点击这里，在人们走进来时把他们带到另一张地图。",
            map: "选择他们要去的地图。",
            startArea: "然后选择他们到达的位置：该地图的默认起始区域，或某个有名称的起始区域。",
        },
        tooltip: {
            title: "进入时的提示",
            open: "点击这里，向走进来的人显示一些信息。",
            text: "在这里填写。选择它在屏幕上显示多久，或者一直显示。",
        },
        focusable: {
            title: "显示整个区域",
            open: "点击这里，当有人走进来时，视图会缩放以显示整个区域：适用于舞台或会议桌。",
            margin: "在区域周围留一些空间，让边缘也能显示出来。",
        },
        podium: {
            title: "向全体观众讲话",
            open: "点击这里，把它变成讲台：站在上面的人可以向对应观众区域里的所有人讲话。",
            name: "给它起个名字。然后在地图上点击观众所在的区域，或画出一个。",
            audience: "点击这里，把这个区域设为观众区。",
            link: "在列表中选择讲台：这个区域里的所有人都会听到站在讲台上的人。",
        },
        rights: {
            title: "选择谁能进入",
            open: "点击这里，选择谁可以进入这个区域，以及谁可以修改它。",
            edit: "**{edit}**：拥有其中任一标签的成员可以在这个区域放置、修改或删除对象，即使他们平时无法使用地图编辑器。",
            access: "**{access}**：只有拥有其中任一标签的成员才能进入这个区域。留空则允许所有人进入。",
        },
    },
    chat: {
        add: {
            title: "分享的不只是文字",
            open: "点击这里，看看还能分享什么。",
            text: "发送文件、发起投票，或为本讨论中的所有人打开共享文档或白板。",
            bubble: "发送文件、发起投票、收集小组的问题，或为这里的所有人打开共享文档或白板。",
        },
        invitation: {
            title: "有人想和您聊天",
            text: "此人想给您发消息。点击 **{accept}** 即可阅读并回复：这段对话会保留在您的聊天中。点击 ✕ 可拒绝。",
        },
        directMessage: {
            title: "给任何人发消息",
            userList: "点击这里，与此人开始对话。与气泡聊天不同，这段对话会被保留：之后您和对方都能在聊天中找到它。",
            wokaMenu:
                "点击 **{sendMessage}**，与此人开始对话。与气泡聊天不同，这段对话会被保留：之后您和对方都能在聊天中找到它。",
        },
        createRoom: {
            title: "发起讨论",
            open: "点击这里发起新的讨论。",
            text: "**{createRoom}**：用于某个话题或团队，与气泡聊天不同，其中的消息会被保留。**{createFolder}**：用于将讨论归类。",
        },
        mute: {
            title: "讨论太热闹了？",
            open: "某个讨论给您发了很多通知。点击这里打开它。",
            panel: "点击这里关闭它的通知。",
            text: "点击 **{mute}**：消息仍保留在这里，但不再通知您。",
        },
        inviteMembers: {
            title: "邀请更多人",
            open: "点击这里查看此讨论中有哪些人。",
            text: "点击 **{invite}** 添加成员。",
        },
        phone: {
            title: "在手机上查看消息",
            open: "打开聊天设置。",
            advanced: "点击 **{advanced}** 查看您的聊天服务器地址。",
            text: "在手机上安装 Element，然后登录此服务器。请参阅[完整文档]({url})。",
        },
    },
    navigation: {
        openMenu: "点击此处打开 **{menu}** 菜单。",
        talkTo: {
            title: "去找某人",
            open: "点击某人名字旁边的 ⋯。",
            text: "**{talkTo}** 会带您走到对方身边。**{locate}** 会显示对方在哪里。",
        },
        invite: {
            title: "请某人来找您",
            open: "点击某人的名字，即可在地图上看到对方并打开其菜单。",
            text: "点击 **{invite}**：对方会收到通知，接受后就会走到您身边。",
        },
        walkToDesk: {
            title: "回到您的办公桌",
            text: "点击 **{desk}** 或按 {keys}，即可从任何地方回到您的办公桌。",
            textWithoutKey: "点击 **{desk}**，即可从任何地方回到您的办公桌。",
        },
        shareLink: {
            title: "把某人带到您身边",
            open: "点击 **{share}** 获取此地图的链接。",
            text: "复制链接前请先开启此选项：打开链接的人会直接走到您身边。",
        },
        explorerSearch: {
            title: "查找地点",
            open: "点击此处探索此地图。",
            text: "输入房间或物品的名称，即可在地图上找到它。",
        },
    },
    presence: {
        status: {
            title: "需要专注？",
            open: "打开此菜单以更改您的状态。",
            text: "点击 **{doNotDisturb}**。这样就没有人能与您开始对话了！",
        },
        sayThink: {
            title: "说或想点什么",
            open: "点击此按钮，在您的 Woka 上方写一条消息。",
            say: {
                title: "不用麦克风也能说话",
                text: "点击 **{say}** 或按 <kbd>{enter}</kbd>，然后输入内容。所有能看到您 Woka 的人都能读到。",
            },
            think: {
                title: "留下一个想法",
                text: "点击 **{think}** 或按 <kbd>{ctrl}</kbd> + <kbd>{enter}</kbd>。在您移动之前，想法会一直留在您的头顶。",
            },
        },
        emotes: {
            title: "用表情做出反应",
            open: "点击此按钮查看您的表情。",
            pick: "选择一个表情来做出反应。按 <kbd>{first}</kbd> 到 <kbd>{last}</kbd> 键也可以。",
            edit: "点击 **{edit}** 选择任意其他表情。",
        },
        companion: {
            title: "带上一位同伴",
            open: "喜欢猫和狗？打开此菜单选择一只宠物。",
            text: "点击 **{companion}** 并选择您的同伴。它会跟随您的 Woka 到处走。",
        },
        woka: {
            title: "换个形象",
            open: "您的 Woka 形象并非一成不变。打开此菜单即可更改。",
            text: "想换个新形象时，随时点击 **{woka}**。",
        },
    },
    worldAdmin: {
        openTab: "打开 **{tab}** 设置。",
        announcement: {
            title: "发送公告",
            open: "一次通知所有人：点击这里发送公告。",
            audience: "选择谁会收到：此房间里的人，或世界中的所有房间。",
            place: "想把大家召集起来？选择一个有名称的区域：公告会带一个按钮，把大家带到那里。",
        },
        goLive: {
            title: "对所有人讲话",
            open: "点击这里，用扩音器一次对所有人讲话，无论他们在地图上的哪里。",
            start: "准备好后就开始直播：**{whoHears}** 下列出的所有人都能看到并听到你。有麦克风就够了，摄像头可选。",
        },
        megaphoneSetup: {
            title: "设置扩音器",
            open: "想在全员大会或活动中一次对所有人讲话？点击这里设置扩音器。",
            enable: "打开扩音器。",
            scope: "选择谁能听到直播：此房间里的人，或世界中所有房间里的人。",
            rights: "选择谁可以直播。留空则任何人都可以：添加一个标签，例如 **admin**，只让拥有它的人直播。然后保存：**{goLive}** 会出现在他们的 **{menu}** 菜单中。",
        },
        recordingSettings: {
            title: "选择谁可以录制",
            open: "点击这里，选择谁可以录制此房间中的对话。",
            rights: "目前，任何已登录的人都可以录制对话。添加一个标签，例如 **admin**，只让拥有它的人录制，然后保存。",
        },
    },
    app: {
        allSettings: "点击 **{settings}**。",
        awayMode: {
            title: "在其他窗口中也保持可见",
            open: "你在其他窗口时，摄像头是关闭的：这就是离开模式。打开此菜单即可更改。",
            camera: "打开此项：切换到其他窗口时摄像头保持开启，路过的人仍能看到你。",
        },
        notifications: {
            title: "知道有人给你发消息",
            open: "你在其他窗口时收到了消息。打开此菜单，下次就会收到通知。",
            switch: "打开此项，然后在浏览器中允许通知：即使在其他标签页，有人给你发消息或来找你说话时你也会知道。",
        },
        desktop: {
            title: "获取桌面应用",
            text: "WorkAdventure 有自己的电脑应用。在其他应用中工作时，迷你窗口让你的同事始终在视线之内；你可以在共享的屏幕上添加批注；它还可以随电脑一起启动。\n\n[下载桌面应用]({url})",
        },
        blockAmbient: {
            title: "这里的声音",
            volume: "这里正在播放音乐或声音。在这里调低音量，或点击扬声器将其静音。若永远不想听到环境音和音乐，请在 **{settings}** 中打开 **{block}**。",
        },
    },
} satisfies Translation["onboarding"];
