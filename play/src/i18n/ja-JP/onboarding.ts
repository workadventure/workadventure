import type { Translation } from "../i18n-types";

export default {
    welcome: {
        title: "{worldName}へようこそ！ 🚀",
        description:
            "移動、チャット、リアルタイムでのコラボレーションが可能な仮想世界を探索する準備をしましょう。始めるための簡単なツアーをしましょう！",
    },
    movement: {
        title: "移動する",
        descriptionDesktop:
            "矢印キーまたはWASDでキャラクターを移動できます。右クリックでも移動できます。今すぐ移動してみてください！",
        descriptionTouch:
            "マップをタップするとその場所へ移動し、ドラッグすると周りを見渡せます。今すぐ移動してみてください！",
        next: "次へ",
    },
    communication: {
        title: "コミュニケーションバブル",
        description:
            "他のプレイヤーに近づくと、自動的にコミュニケーションバブルに入ります。同じバブル内の他のプレイヤーとチャットできます！",
    },
    lockBubble: {
        title: "会話をロックする",
        description:
            "ロックボタンをクリックして、他のプレイヤーが会話バブルに参加できないようにします。プライベートな議論に便利です！",
    },
    screenSharing: {
        title: "画面を共有する",
        description: "会話バブル内の他のプレイヤーと画面を共有します。プレゼンテーションやコラボレーションに最適です！",
    },
    pictureInPicture: {
        title: "ピクチャーインピクチャー",
        description:
            "ピクチャーインピクチャーモードを使用して、マップをナビゲートしながらビデオ通話を表示し続けます。マルチタスクに最適です！",
    },
    complete: {
        title: "準備完了です！ 🎉",
        description:
            "{worldName}の基本を学びました！自由に探索し、新しい人と出会い、楽しんでください。必要に応じて、メニューからいつでもヘルプにアクセスできます。",
    },
    tips: {
        label: "ヒント",
        next: "次へ",
        previous: "戻る",
        gotIt: "わかりました",
        close: "閉じる",
        stopShowing: "ヒントを表示しない",
        restartTutorial: "チュートリアルをやり直す",
        showMe: "見てみる",
        notNow: "後で",
    },
    help: {
        inConversation: "会話中に使えます",
        inMapEditor: "マップエディターで使えます",
        inUserList: "ユーザーリストで使えます",
        notHere: "ここでは今は使えません",
        remindMe: "リマインド",
        showTips: "ヒントを自動で表示",
        groups: {
            world: "このワールド",
            tutorial: "初回訪問",
            announcement: "新機能",
            conversation: "会話",
            chat: "チャット",
            presence: "ステータスと表現",
            mapEditor: "マップエディター",
            navigation: "人や場所を探す",
            worldAdmin: "ワールド管理ツール",
            app: "アプリと設定",
        },
        unseen: "新着 {count} 件",
    },
    releaseNotes: {
        title: "WorkAdventure {version} の新機能",
    },
    mapEditorTour: {
        title: "マップエディターで家具を配置する",
        openMenu: {
            title: "この場所を自分らしく",
            text: "このマップは編集できます。**{menu}** メニューを開いて始めましょう。",
        },
        openEditor: "**{editor}** をクリックしてください。",
        placeObject: {
            title: "家具を配置する",
            text: "このリストからオブジェクトを選び、マップをクリックして配置します。",
        },
    },
    conversation: {
        background: {
            title: "後ろに映るものを隠す",
            open: "この矢印をクリックすると、カメラの設定が開きます。",
            text: "**{background}** をクリックすると、背景をぼかしたり、画像に置き換えたりできます。",
        },
        annotate: {
            title: "共有画面に描き込む",
            text: "鉛筆をクリックすると、指し示したり描いたりできます。会話中の全員にリアルタイムで表示されます。",
        },
        raiseHand: {
            title: "発言を求める",
            text: "このボタンをクリックすると、話をさえぎらずに手を挙げられます。次が誰の番か、全員にわかります。",
            audience:
                "このボタンをクリックすると、手を挙げられます。話している人に表示され、あなたに発言権を与えることができます。",
        },
        invite: {
            title: "誰か足りませんか？",
            open: "ここをクリックすると、この会話の参加者が表示されます。",
            text: "**{invite}** をクリックして、リストから相手を選んでください。相手が承諾すると、あなたのところまで歩いてきます。",
        },
        recording: {
            title: "この会話を記録に残す",
            text: "このボタンをクリックすると録画できます。録画が始まったことは全員に通知されます。",
        },
        follow: {
            title: "みんなを案内する",
            text: "このボタンをクリックするか、{keys} を押してください。承諾した人があなたと一緒に歩きます。",
            textWithoutKey: "このボタンをクリックしてください。承諾した人があなたと一緒に歩きます。",
        },
    },
    navigation: {
        openMenu: "ここをクリックして **{menu}** メニューを開いてください。",
        talkTo: {
            title: "誰かに会いに行く",
            open: "相手の名前の横にある ⋯ をクリックしてください。",
            text: "**{talkTo}** でその人のところまで歩いて行けます。**{locate}** で居場所を確認できます。",
        },
        invite: {
            title: "誰かを呼ぶ",
            open: "名前をクリックすると、マップ上でその人を表示し、メニューを開きます。",
            text: "**{invite}** をクリックしてください。相手に通知が届き、承諾するとあなたのところまで歩いてきます。",
        },
        walkToDesk: {
            title: "自分のデスクに戻る",
            text: "**{desk}** をクリックするか {keys} を押すと、どこからでも自分のデスクに戻れます。",
            textWithoutKey: "**{desk}** をクリックすると、どこからでも自分のデスクに戻れます。",
        },
        shareLink: {
            title: "誰かを自分のところに呼ぶ",
            open: "**{share}** をクリックして、このマップへのリンクを取得してください。",
            text: "リンクをコピーする前にこれをオンにしてください。リンクを開いた人はまっすぐあなたのところまで歩いてきます。",
        },
        explorerSearch: {
            title: "場所を探す",
            open: "ここをクリックしてこのマップを探索してください。",
            text: "部屋やオブジェクトの名前を入力すると、マップ上で見つけられます。",
        },
    },
    presence: {
        status: {
            title: "集中したいですか？",
            open: "このメニューを開いてステータスを変更します。",
            text: "**{doNotDisturb}** をクリックしてください。これで誰もあなたと会話を始められなくなります！",
        },
        sayThink: {
            title: "言う・考える",
            open: "このボタンをクリックすると、Woka の上にメッセージを書けます。",
            say: {
                title: "マイクなしで話す",
                text: "**{say}** をクリックするか <kbd>{enter}</kbd> を押して、入力してください。あなたの Woka が見える人全員が読めます。",
            },
            think: {
                title: "考えを残す",
                text: "**{think}** をクリックするか <kbd>{ctrl}</kbd> + <kbd>{enter}</kbd> を押してください。考えは、移動するまで頭の上に残ります。",
            },
        },
        emotes: {
            title: "エモートで反応する",
            open: "このボタンをクリックすると、エモートが表示されます。",
            pick: "エモートを選んで反応しましょう。<kbd>{first}</kbd> から <kbd>{last}</kbd> のキーでも同じことができます。",
            edit: "**{edit}** をクリックすると、ほかのエモートを自由に選べます。",
        },
        companion: {
            title: "コンパニオンを連れていこう",
            open: "猫や犬は好きですか？このメニューを開いてペットを選びましょう。",
            text: "**{companion}** をクリックして、お気に入りを選んでください。どこへでも Woka についてきます。",
        },
        woka: {
            title: "見た目を変えよう",
            open: "Woka の見た目はあとから変えられます。このメニューを開いて変更してください。",
            text: "見た目を変えたくなったら、いつでも **{woka}** をクリックしてください。",
        },
    },
} satisfies Translation["onboarding"];
