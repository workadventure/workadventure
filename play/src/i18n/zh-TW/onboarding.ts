import type { Translation } from "../i18n-types";

export default {
    welcome: {
        title: "歡迎來到 {worldName}！ 🚀",
        description: "準備好探索一個虛擬世界，在這裡你可以移動、與他人聊天並即時協作。讓我們快速瀏覽一下，幫助您開始！",
    },
    movement: {
        title: "移動",
        descriptionDesktop: "使用方向鍵或 WASD 移動您的角色。您也可以按滑鼠右鍵來移動。現在試試移動吧！",
        descriptionTouch: "點選地圖即可走到該處，拖曳可以環顧四周。現在試試移動吧！",
        next: "下一步",
    },
    communication: {
        title: "通訊氣泡",
        description: "當您靠近其他玩家時，會自動進入通訊氣泡。您可以在同一個氣泡中與其他玩家聊天！",
    },
    lockBubble: {
        title: "鎖定您的對話",
        description: "點選鎖定按鈕以防止其他人加入您的對話氣泡。這對私人討論很有用！",
    },
    screenSharing: {
        title: "分享您的螢幕",
        description: "與對話氣泡中的其他人分享您的螢幕。非常適合簡報與協作！",
    },
    pictureInPicture: {
        title: "子母畫面",
        description: "使用子母畫面模式，在瀏覽地圖時保持視訊通話可見。非常適合多工處理！",
    },
    complete: {
        title: "您已準備就緒！ 🎉",
        description:
            "您已經學會了 {worldName} 的基礎知識！隨時可以探索、結識新朋友並享受樂趣。如有需要，您隨時可以從選單存取說明。",
    },
    tips: {
        label: "提示",
        next: "下一步",
        previous: "上一步",
        gotIt: "知道了",
        close: "關閉",
        stopShowing: "不再顯示提示",
        restartTutorial: "重新開始教學",
        showMe: "帶我看看",
        notNow: "以後再說",
    },
    help: {
        inConversation: "在對話中可用",
        inScreenShare: "在螢幕分享時可用",
        inMapEditor: "在地圖編輯器中可用",
        inUserList: "在使用者清單中可用",
        inChat: "在聊天中可用",
        inWokaMenu: "在地圖上點選某人時可用",
        inMeetingBar: "分享螢幕時，在桌面應用程式的工具列上",
        notHere: "此處暫不可用",
        remindMe: "提醒我",
        showTips: "自動顯示提示",
        groups: {
            world: "本世界",
            tutorial: "首次造訪",
            announcement: "新功能",
            conversation: "對話",
            chat: "聊天",
            presence: "狀態與表情",
            mapEditor: "地圖編輯器",
            navigation: "尋找人員與地點",
            worldAdmin: "世界管理工具",
            app: "應用程式與設定",
        },
        unseen: "{count} 個新項目",
    },
    releaseNotes: {
        title: "WorkAdventure {version} 新功能",
    },
    mapEditorTour: {
        title: "使用地圖編輯器擺放家具",
        openMenu: {
            title: "打造你的專屬空間",
            text: "你可以修改這張地圖。開啟 **{menu}** 選單開始吧。",
        },
        openEditor: "點擊 **{editor}**。",
        placeObject: {
            title: "擺放家具",
            text: "從清單中選擇一個物件，然後點擊地圖進行擺放。",
            move: "要瀏覽地圖，請按住滑鼠中鍵拖曳，或按住 <kbd>{space}</kbd> 的同時點選並拖曳。",
        },
    },
    conversation: {
        background: {
            title: "隱藏您身後的環境",
            open: "點選此箭頭以開啟攝影機設定。",
            text: "點選 **{background}** 可模糊背景，或將其替換為圖片。",
        },
        annotate: {
            title: "在分享畫面上繪圖",
            text: "點選鉛筆，即可指出內容或繪圖。對話中的所有人都能即時看到。",
        },
        desktopAnnotate: {
            title: "在分享的內容上繪圖",
            text: "點擊鉛筆即可在螢幕上指示或繪圖，觀看者會即時看到。僅適用於整個螢幕：如果你分享的是視窗，請在 **…** > **{switchShare}** 中選擇一個螢幕。",
        },
        raiseHand: {
            title: "請求發言",
            text: "點選此按鈕舉手，不會打斷他人。所有人都能看到接下來輪到誰。",
            audience: "點選此按鈕舉手。發言者會看到，並可以把發言權交給您。",
        },
        invite: {
            title: "還缺誰嗎？",
            open: "點選此處查看誰在此對話中。",
            text: "點選 **{invite}**，並在清單中選擇一個人。對方接受後，就會走到您身邊。",
        },
        recording: {
            title: "為此對話留下記錄",
            text: "點選此按鈕進行錄製。所有人都會收到錄製已開始的提示。",
        },
        follow: {
            title: "帶大家逛一逛",
            text: "點選此按鈕，或按 {keys}。接受的人會跟您一起走。",
            textWithoutKey: "點選此按鈕。接受的人會跟您一起走。",
        },
        resize: {
            title: "放大視訊",
            text: "向下拖曳此控點，讓視訊有更多空間。",
        },
    },
    mapEditor: {
        selectObject: {
            title: "物件還能做更多",
            text: "點選地圖上的物件，為它加上連結、檔案或聲音。",
        },
        upload: {
            title: "您自己的圖片",
            text: "把您的標誌、海報或照片放到地圖上：將圖片拖放到這裡，或點選以選擇一張。",
        },
        link: {
            title: "從地圖開啟網站",
            text: "點選這裡，讓此物件或區域開啟網站或文件：共用白板、表單、您的內部網站。",
        },
        file: {
            title: "分享文件",
            text: "點選這裡，讓此物件或區域開啟檔案，例如 PDF 或圖片。",
        },
        sound: {
            title: "加入聲音",
            text: "點選這裡播放聲音或音樂。",
        },
        searchable: {
            title: "容易找到",
            text: "開啟後，可在 **{explore}** 中依名稱搜尋到此物件或區域。",
        },
        areaTool: {
            title: "不只是裝飾，還能打造場所",
            text: "點選這裡，然後在地圖上畫一個區域，並選擇其中發生什麼：會議室、座位、安靜角落……",
        },
        meetingRoom: {
            title: "會議室",
            open: "點選這裡，把這個區域變成會議室：裡面的所有人無論站在哪裡，都會加入同一個會議。",
            name: "可以為會議室命名。處於兩個不同區域、但會議室名稱相同的人，會參加同一個會議。",
            options: "點選這裡查看更多選項。",
            muted: "適用於參與者眾多的大型會議室：加入的人預設關閉麥克風，不會打斷發言者。",
        },
        desk: {
            title: "為團隊準備座位",
            open: "點選這裡，把它變成可以由某人擁有的座位。擁有座位後，它就成為您的起點。",
            claimMode: "**{dynamic}**：擁有允許標籤的任何人都可以認領它。**{static}**：由您指定它的主人。",
        },
        silent: {
            title: "安靜區域",
            open: "當有人在靜音區域裡時，沒有人能在其中與其開始對話：大家來這裡是為了專注。",
        },
        start: {
            title: "人們抵達的地方",
            open: "點選這裡，讓人們抵達這個區域。",
            type: "**{default}**：人們開啟地圖時抵達這裡。**{hash}**：只有透過以 **#** 加上此區域名稱結尾的連結進入的人才會抵達這裡，例如您分享的連結或另一張地圖的出口。",
            name: "這就是 **#** 後面的名稱，也是其他地圖出口中可選的名稱。請使用唯一的名稱，不要包含空格。",
        },
        exit: {
            title: "通往另一張地圖的門",
            open: "點選這裡，在人們走進來時把他們帶到另一張地圖。",
            map: "選擇他們要去的地圖。",
            startArea: "然後選擇他們抵達的位置：該地圖的預設起始區域，或某個有名稱的起始區域。",
        },
        tooltip: {
            title: "進入時的提示",
            open: "點選這裡，向走進來的人顯示一些資訊。",
            text: "在這裡填寫。選擇它在螢幕上顯示多久，或者一直顯示。",
        },
        focusable: {
            title: "顯示整個區域",
            open: "點選這裡，當有人走進來時，畫面會縮放以顯示整個區域：適用於舞台或會議桌。",
            margin: "在區域周圍留一些空間，讓邊緣也能顯示出來。",
        },
        podium: {
            title: "向全體觀眾講話",
            open: "點選這裡，把它變成講台：站在上面的人可以向對應觀眾區域裡的所有人講話。",
            name: "幫它取個名字。然後在地圖上點選觀眾所在的區域，或畫出一個。",
            audience: "點選這裡，把這個區域設為觀眾區。",
            link: "在清單中選擇講台：這個區域裡的所有人都會聽到站在講台上的人。",
        },
        rights: {
            title: "選擇誰能進入",
            open: "點選這裡，選擇誰可以進入這個區域，以及誰可以修改它。",
            edit: "**{edit}**：擁有其中任一標籤的成員可以在這個區域放置、修改或刪除物件，即使他們平時無法使用地圖編輯器。",
            access: "**{access}**：只有擁有其中任一標籤的成員才能進入這個區域。留空則允許所有人進入。",
        },
    },
    chat: {
        add: {
            title: "分享的不只是文字",
            open: "點選這裡，看看還能分享什麼。",
            text: "傳送檔案、發起投票，或為此討論中的所有人開啟共用文件或白板。",
            bubble: "傳送檔案、發起投票、收集小組的問題，或為這裡的所有人開啟共用文件或白板。",
        },
        invitation: {
            title: "有人想和您聊天",
            text: "此人想傳訊息給您。點選 **{accept}** 即可閱讀並回覆：這段對話會保留在您的聊天中。點選 ✕ 可拒絕。",
        },
        directMessage: {
            title: "傳訊息給任何人",
            userList: "點選這裡，與此人開始對話。與氣泡聊天不同，這段對話會被保留：之後您和對方都能在聊天中找到它。",
            wokaMenu:
                "點選 **{sendMessage}**，與此人開始對話。與氣泡聊天不同，這段對話會被保留：之後您和對方都能在聊天中找到它。",
        },
        createRoom: {
            title: "發起討論",
            open: "點選這裡發起新的討論。",
            text: "**{createRoom}**：用於某個主題或團隊，與氣泡聊天不同，其中的訊息會被保留。**{createFolder}**：用於將討論分類。",
        },
        mute: {
            title: "討論太熱鬧了？",
            open: "某個討論傳給您很多通知。點選這裡開啟它。",
            panel: "點選這裡關閉它的通知。",
            text: "點選 **{mute}**：訊息仍保留在這裡，但不再通知您。",
        },
        inviteMembers: {
            title: "邀請更多人",
            open: "點選這裡查看此討論中有哪些人。",
            text: "點選 **{invite}** 新增成員。",
        },
        phone: {
            title: "在手機上查看訊息",
            open: "開啟聊天設定。",
            advanced: "點選 **{advanced}** 查看您的聊天伺服器位址。",
            text: "在手機上安裝 Element，然後登入此伺服器。請參閱[完整文件]({url})。",
        },
    },
    navigation: {
        openMenu: "點選此處開啟 **{menu}** 選單。",
        talkTo: {
            title: "去找某人",
            open: "點選某人名字旁邊的 ⋯。",
            text: "**{talkTo}** 會帶您走到對方身邊。**{locate}** 會顯示對方在哪裡。",
        },
        invite: {
            title: "請某人來找您",
            open: "點選某人的名字，即可在地圖上看到對方並開啟其選單。",
            text: "點選 **{invite}**：對方會收到通知，接受後就會走到您身邊。",
        },
        walkToDesk: {
            title: "回到您的辦公桌",
            text: "點選 **{desk}** 或按 {keys}，即可從任何地方回到您的辦公桌。",
            textWithoutKey: "點選 **{desk}**，即可從任何地方回到您的辦公桌。",
        },
        shareLink: {
            title: "把某人帶到您身邊",
            open: "點選 **{share}** 取得此地圖的連結。",
            text: "複製連結前請先開啟此選項：開啟連結的人會直接走到您身邊。",
        },
        explorerSearch: {
            title: "尋找地點",
            open: "點選此處探索此地圖。",
            text: "輸入房間或物件的名稱，即可在地圖上找到它。",
        },
    },
    presence: {
        status: {
            title: "需要專注嗎？",
            open: "開啟此選單以變更您的狀態。",
            text: "點選 **{doNotDisturb}**。這樣就沒有人能與您開始對話了！",
        },
        sayThink: {
            title: "說或想點什麼",
            open: "點選此按鈕，在您的 Woka 上方寫一則訊息。",
            say: {
                title: "不用麥克風也能說話",
                text: "點選 **{say}** 或按 <kbd>{enter}</kbd>，然後輸入內容。所有看得到您 Woka 的人都能讀到。",
            },
            think: {
                title: "留下一個想法",
                text: "點選 **{think}** 或按 <kbd>{ctrl}</kbd> + <kbd>{enter}</kbd>。在您移動之前，想法會一直留在您的頭頂。",
            },
        },
        emotes: {
            title: "用表情做出回應",
            open: "點選此按鈕查看您的表情。",
            pick: "選擇一個表情來做出回應。按 <kbd>{first}</kbd> 到 <kbd>{last}</kbd> 鍵也可以。",
            edit: "點選 **{edit}** 選擇任何其他表情。",
        },
        companion: {
            title: "帶上一位夥伴",
            open: "喜歡貓和狗嗎？開啟此選單選擇一隻寵物。",
            text: "點選 **{companion}** 並選擇您的夥伴。它會跟著您的 Woka 到處走。",
        },
        woka: {
            title: "換個造型",
            open: "您的 Woka 造型並非一成不變。開啟此選單即可變更。",
            text: "想換個新造型時，隨時點選 **{woka}**。",
        },
    },
    worldAdmin: {
        openTab: "打開 **{tab}** 設定。",
        announcement: {
            title: "發送公告",
            open: "一次通知所有人：點擊這裡發送公告。",
            audience: "選擇誰會收到：此房間裡的人，或世界中的所有房間。",
            place: "想把大家召集起來？選擇一個有名稱的區域：公告會帶一個按鈕，把大家帶到那裡。",
        },
        goLive: {
            title: "對所有人講話",
            open: "點擊這裡，用擴音器一次對所有人講話，無論他們在地圖上的哪裡。",
            start: "準備好後就開始直播：**{whoHears}** 下列出的所有人都能看到並聽到你。有麥克風就夠了，攝影機可選。",
        },
        megaphoneSetup: {
            title: "設定擴音器",
            open: "想在全員大會或活動中一次對所有人講話？點擊這裡設定擴音器。",
            enable: "打開擴音器。",
            scope: "選擇誰能聽到直播：此房間裡的人，或世界中所有房間裡的人。",
            rights: "選擇誰可以直播。留空則任何人都可以：新增一個標籤，例如 **admin**，只讓擁有它的人直播。然後儲存：**{goLive}** 會出現在他們的 **{menu}** 選單中。",
        },
        recordingSettings: {
            title: "選擇誰可以錄製",
            open: "點擊這裡，選擇誰可以錄製此房間中的對話。",
            rights: "目前，任何已登入的人都可以錄製對話。新增一個標籤，例如 **admin**，只讓擁有它的人錄製，然後儲存。",
        },
    },
    app: {
        allSettings: "點擊 **{settings}**。",
        awayMode: {
            title: "在其他視窗中也保持可見",
            open: "你在其他視窗時，攝影機是關閉的：這就是離開模式。打開此選單即可更改。",
            camera: "打開此項：切換到其他視窗時攝影機保持開啟，路過的人仍能看到你。",
        },
        notifications: {
            title: "知道有人傳訊息給你",
            open: "你在其他視窗時收到了訊息。打開此選單，下次就會收到通知。",
            switch: "打開此項，然後在瀏覽器中允許通知：即使在其他分頁，有人傳訊息給你或來找你說話時你也會知道。",
        },
        desktop: {
            title: "取得桌面應用程式",
            text: "WorkAdventure 有專屬的電腦應用程式。在其他應用程式中工作時，迷你視窗讓你的同事一直在視線之內；你可以在分享的畫面上加上註解；它也可以隨電腦一起啟動。\n\n[下載桌面應用程式]({url})",
        },
        blockAmbient: {
            title: "這裡的聲音",
            volume: "這裡正在播放音樂或聲音。在這裡調低音量，或點擊喇叭將其靜音。若永遠不想聽到環境音和音樂，請在 **{settings}** 中打開 **{block}**。",
        },
    },
} satisfies Translation["onboarding"];
