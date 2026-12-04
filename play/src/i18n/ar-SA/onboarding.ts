import type { Translation } from "../i18n-types";

export default {
    welcome: {
        title: "Welcome to {worldName}! 🚀",
        description:
            "Get ready to explore a virtual world where you can move around, chat with others, and collaborate in real-time. Let's take a quick tour to help you get started!",
    },
    movement: {
        title: "Move around",
        descriptionDesktop:
            "Use your keyboard arrow keys or WASD to move your character. You can also right-click to move. Try moving now!",
        descriptionTouch: "Tap on the map to walk there, and drag to look around. Try moving now!",
        next: "Next",
    },
    communication: {
        title: "Communication bubbles",
        description:
            "When you get close to other players, you'll automatically enter a communication bubble. You can chat with others in the same bubble!",
    },
    lockBubble: {
        title: "Lock your conversation",
        description:
            "Click the lock button to prevent others from joining your conversation bubble. This is useful for private discussions!",
    },
    screenSharing: {
        title: "Share your screen",
        description:
            "Share your screen with others in your conversation bubble. Perfect for presentations and collaboration!",
    },
    pictureInPicture: {
        title: "Picture in Picture",
        description:
            "Use Picture in Picture mode to keep video calls visible while you navigate the map. Great for multitasking!",
    },
    complete: {
        title: "You're all set! 🎉",
        description:
            "You've learned the basics of {worldName}! Feel free to explore, meet new people, and have fun. You can always access help from the menu if you need it.",
    },
    tips: {
        label: "نصيحة",
        next: "التالي",
        previous: "السابق",
        gotIt: "فهمت",
        close: "إغلاق",
        stopShowing: "إيقاف عرض النصائح",
        restartTutorial: "إعادة تشغيل الدليل التعليمي",
        showMe: "أرني",
        notNow: "ليس الآن",
    },
    help: {
        inConversation: "أثناء محادثة",
        inMapEditor: "في محرر الخريطة",
        inUserList: "في قائمة المستخدمين",
        inChat: "في الدردشة",
        inWokaMenu: "عندما تنقر على شخص ما في الخريطة",
        notHere: "غير متاح هنا حاليًا",
        remindMe: "ذكّرني",
        showTips: "عرض النصائح تلقائيًا",
        groups: {
            world: "هذا العالم",
            tutorial: "الزيارة الأولى",
            announcement: "الجديد",
            conversation: "المحادثات",
            chat: "الدردشة",
            presence: "الحالة والتعبير",
            mapEditor: "محرر الخرائط",
            navigation: "العثور على الأشخاص والأماكن",
            worldAdmin: "أدوات إدارة العالم",
            app: "التطبيق والإعدادات",
        },
        unseen: "{count} جديد",
    },
    releaseNotes: {
        title: "ما الجديد في WorkAdventure {version}",
    },
    mapEditorTour: {
        title: "ضع الأثاث باستخدام محرر الخريطة",
        openMenu: {
            title: "اجعل هذا المكان مكانك",
            text: "يمكنك تعديل هذه الخريطة. افتح قائمة **{menu}** للبدء.",
        },
        openEditor: "انقر على **{editor}**.",
        placeObject: {
            title: "ضع الأثاث",
            text: "اختر عنصرًا من هذه القائمة، ثم انقر على الخريطة لوضعه.",
            move: "للتجول في الخريطة، اسحبها بزر الفأرة الأوسط، أو اضغط مع الاستمرار على <kbd>{space}</kbd> أثناء النقر والسحب.",
        },
    },
    conversation: {
        background: {
            title: "أخفِ ما خلفك",
            open: "انقر على هذا السهم لفتح إعدادات الكاميرا.",
            text: "انقر على **{background}** لتمويه خلفيتك أو استبدالها بصورة.",
        },
        annotate: {
            title: "ارسم على الشاشة المشتركة",
            text: "انقر على القلم للإشارة إلى شيء ما أو للرسم. يراه كل من في المحادثة مباشرة.",
        },
        raiseHand: {
            title: "اطلب الكلمة",
            text: "انقر على هذا الزر لرفع يدك دون مقاطعة أحد. يرى الجميع من عليه الدور.",
            audience: "انقر على هذا الزر لرفع يدك. يراها المتحدث ويمكنه أن يعطيك الكلمة.",
        },
        invite: {
            title: "هل ينقص أحد؟",
            open: "انقر هنا لمعرفة من يشارك في هذه المحادثة.",
            text: "انقر على **{invite}** واختر شخصًا من القائمة. بمجرد أن يقبل، سيأتي إليك.",
        },
        recording: {
            title: "احتفظ بسجل لهذه المحادثة",
            text: "انقر على هذا الزر لتسجيلها. يُبلَّغ الجميع بأن التسجيل قد بدأ.",
        },
        follow: {
            title: "اصطحب الآخرين في جولة",
            text: "انقر على هذا الزر، أو اضغط على {keys}. من يقبل يسير معك.",
            textWithoutKey: "انقر على هذا الزر. من يقبل يسير معك.",
        },
    },
    mapEditor: {
        selectObject: {
            title: "يمكن للكائنات أن تفعل المزيد",
            text: "انقر على كائن في الخريطة لتضيف إليه رابطًا أو ملفًا أو صوتًا.",
        },
        upload: {
            title: "صورك الخاصة",
            text: "ضع شعارك أو ملصقًا أو صورة على الخريطة: أفلت صورة هنا، أو انقر لاختيار واحدة.",
        },
        link: {
            title: "افتح موقعًا من الخريطة",
            text: "انقر هنا لجعل هذا الكائن أو هذه المنطقة يفتح موقعًا إلكترونيًا أو مستندًا: سبورة مشتركة، أو نموذجًا، أو شبكتك الداخلية.",
        },
        file: {
            title: "شارك مستندًا",
            text: "انقر هنا لجعل هذا الكائن أو هذه المنطقة يفتح ملفًا، مثل ملف PDF أو صورة.",
        },
        sound: {
            title: "أضف صوتًا",
            text: "انقر هنا لتشغيل صوت أو موسيقى.",
        },
        searchable: {
            title: "سهل العثور عليه",
            text: "فعّل هذا الخيار ليصبح هذا الكائن أو هذه المنطقة قابلًا للبحث باسمه في **{explore}**.",
        },
        areaTool: {
            title: "اصنع أماكن، لا مجرد ديكور",
            text: "انقر هنا، ثم ارسم منطقة على الخريطة واختر ما يحدث فيها: غرفة اجتماع، أو مكتب، أو ركن هادئ…",
        },
        meetingRoom: {
            title: "غرفة اجتماع",
            open: "انقر هنا لتجعل هذه المنطقة غرفة اجتماع: كل من بداخلها ينضم إلى الاجتماع نفسه، أينما وقف.",
            name: "يمكنك تسمية الغرفة إن أردت. الأشخاص الموجودون في منطقتين مختلفتين لهما اسم الغرفة نفسه يشاركون في الاجتماع نفسه.",
            options: "انقر هنا لمزيد من الخيارات.",
            muted: "مفيد في غرفة اجتماع كبيرة فيها مشاركون كثيرون: من ينضم يكون الميكروفون لديه مغلقًا، فلا يقاطع المتحدث.",
        },
        desk: {
            title: "مكاتب لفريقك",
            open: "انقر هنا لتحويلها إلى مكتب يمكن لشخص ما أن يمتلكه. عندما تمتلك مكتبًا، يصبح نقطة انطلاقك.",
            claimMode:
                "**{dynamic}**: يمكن لأي شخص لديه الوسوم المسموح بها أن يطالب به لنفسه. **{static}**: أنت تختار مالكه.",
        },
        silent: {
            title: "منطقة هادئة",
            open: "عندما يكون شخص ما في منطقة صامتة، لا يمكن لأحد أن يبدأ محادثة معه بداخلها: يأتي الناس إلى هنا للتركيز.",
        },
        start: {
            title: "حيث يصل الناس",
            open: "انقر هنا ليصل الناس إلى هذه المنطقة.",
            type: "**{default}**: يصل الناس إلى هنا عندما يفتحون الخريطة. **{hash}**: فقط من يأتون عبر رابط ينتهي بـ **#** واسم هذه المنطقة، من رابط تشاركه أو من مخرج خريطة أخرى.",
            name: "هذا هو الاسم الذي يأتي بعد **#**، والاسم الذي تعرضه مخارج الخرائط الأخرى. اجعله فريدًا وبدون مسافات.",
        },
        exit: {
            title: "باب إلى خريطة أخرى",
            open: "انقر هنا لنقل الناس إلى خريطة أخرى عندما يدخلون.",
            map: "اختر الخريطة التي يذهبون إليها.",
            startArea: "ثم المكان الذي يصلون إليه فيها: منطقة البداية الافتراضية، أو إحدى مناطق البداية المسماة.",
        },
        tooltip: {
            title: "رسالة عند الدخول",
            open: "انقر هنا لعرض معلومات لمن يدخل.",
            text: "اكتبها هنا. اختر مدة بقائها على الشاشة، أو أبقها ظاهرة.",
        },
        focusable: {
            title: "إظهار المنطقة كاملة",
            open: "انقر هنا ليتم تكبير العرض ليُظهر المنطقة كاملة عندما يدخلها أحد: لمسرح أو طاولة اجتماعات.",
            margin: "اترك بعض المساحة حول المنطقة لتظهر حوافها أيضًا.",
        },
        podium: {
            title: "تحدّث إلى جمهور كامل",
            open: "انقر هنا لتحويلها إلى منصة: من يقف عليها يتحدث إلى الجميع في منطقة الجمهور المرتبطة بها.",
            name: "أعطها اسمًا. ثم انقر على منطقة جمهورها في الخريطة، أو ارسمها.",
            audience: "انقر هنا لجعل هذه المنطقة هي الجمهور.",
            link: "اختر المنصة من هذه القائمة: سيسمع كل من في هذه المنطقة من يقف عليها.",
        },
        rights: {
            title: "اختر من يمكنه الدخول",
            open: "انقر هنا لتختار من يمكنه دخول هذه المنطقة، ومن يمكنه تعديلها.",
            edit: "**{edit}**: يمكن للأعضاء الذين لديهم أحد هذه الوسوم وضع الكائنات أو تعديلها أو إزالتها في هذه المنطقة، حتى لو لم يكن لديهم عادةً وصول إلى محرر الخريطة.",
            access: "**{access}**: فقط الأعضاء الذين لديهم أحد هذه الوسوم يمكنهم دخول المنطقة. اتركه فارغًا للسماح للجميع بالدخول.",
        },
    },
    chat: {
        add: {
            title: "شارك أكثر من الكلمات",
            open: "انقر هنا لترى ما يمكنك مشاركته أيضًا.",
            text: "أرسل ملفًا، أو ابدأ استطلاعًا، أو افتح مستندًا أو سبورة مشتركة مع الجميع في هذا النقاش.",
            bubble: "أرسل ملفًا، أو ابدأ استطلاعًا، أو اجمع أسئلة المجموعة، أو افتح مستندًا أو سبورة مشتركة مع جميع الحاضرين هنا.",
        },
        invitation: {
            title: "شخص ما يريد الدردشة معك",
            text: "هذا الشخص يريد مراسلتك. انقر على **{accept}** لقراءة رسائله والرد عليها: تُحفظ المحادثة في دردشتك. انقر على ✕ للرفض.",
        },
        directMessage: {
            title: "راسل أي شخص",
            userList:
                "انقر هنا لبدء محادثة مع هذا الشخص. على عكس دردشة الفقاعة، تُحفظ هذه المحادثة: ستجدانها لاحقًا في الدردشة.",
            wokaMenu:
                "انقر على **{sendMessage}** لبدء محادثة مع هذا الشخص. على عكس دردشة الفقاعة، تُحفظ هذه المحادثة: ستجدانها لاحقًا في الدردشة.",
        },
        createRoom: {
            title: "ابدأ نقاشًا",
            open: "انقر هنا لبدء نقاش جديد.",
            text: "**{createRoom}** لموضوع أو فريق: على عكس دردشة الفقاعة، تُحفظ رسائله. **{createFolder}** لتجميع النقاشات.",
        },
        mute: {
            title: "نقاش مزدحم؟",
            open: "يرسل إليك أحد النقاشات الكثير من الإشعارات. انقر هنا لفتحه.",
            panel: "انقر هنا لإيقاف إشعاراته.",
            text: "انقر على **{mute}**: تبقى رسائله هنا، بدون إشعارات.",
        },
        inviteMembers: {
            title: "أضف أشخاصًا",
            open: "انقر هنا لترى من يشارك في هذا النقاش.",
            text: "انقر على **{invite}** لإضافة أشخاص إليه.",
        },
        phone: {
            title: "رسائلك على هاتفك",
            open: "افتح إعدادات الدردشة.",
            advanced: "انقر على **{advanced}** لرؤية عنوان خادم الدردشة الخاص بك.",
            text: "ثبّت Element على هاتفك، ثم سجّل الدخول إلى هذا الخادم. راجع [الوثائق الكاملة]({url}).",
        },
    },
    navigation: {
        openMenu: "انقر هنا لفتح قائمة **{menu}**.",
        talkTo: {
            title: "اذهب لرؤية أحدهم",
            open: "انقر على ⋯ بجانب اسم أحد الأشخاص.",
            text: "**{talkTo}** يأخذك إليه مباشرةً. **{locate}** يُظهر لك مكانه.",
        },
        invite: {
            title: "ادعُ أحدهم للانضمام إليك",
            open: "انقر على اسم أحد الأشخاص لتراه على الخريطة وتفتح قائمته.",
            text: "انقر على **{invite}**: يتلقى إشعارًا، وإذا قبل، يأتي إليك.",
        },
        walkToDesk: {
            title: "العودة إلى مكتبك",
            text: "انقر على **{desk}**، أو اضغط على {keys}، للعودة إلى مكتبك من أي مكان.",
            textWithoutKey: "انقر على **{desk}** للعودة إلى مكتبك من أي مكان.",
        },
        shareLink: {
            title: "اجلب أحدهم إليك",
            open: "انقر على **{share}** للحصول على رابط لهذه الخريطة.",
            text: "فعّل هذا الخيار قبل نسخ الرابط: من يفتحه يأتي إليك مباشرةً.",
        },
        explorerSearch: {
            title: "اعثر على مكان",
            open: "انقر هنا لاستكشاف هذه الخريطة.",
            text: "اكتب اسم غرفة أو عنصر للعثور عليه على الخريطة.",
        },
    },
    presence: {
        status: {
            title: "هل تحتاج إلى التركيز؟",
            open: "افتح هذه القائمة لتغيير حالتك.",
            text: "انقر على **{doNotDisturb}**. لن يتمكن أحد بعد الآن من بدء محادثة معك!",
        },
        sayThink: {
            title: "قل شيئًا أو فكّر فيه",
            open: "انقر على هذا الزر لكتابة رسالة فوق Woka الخاص بك.",
            say: {
                title: "قل شيئًا دون ميكروفون",
                text: "انقر على **{say}** أو اضغط على <kbd>{enter}</kbd>، ثم اكتب. يمكن لكل من يرى Woka الخاص بك قراءة ما كتبته.",
            },
            think: {
                title: "اترك فكرة",
                text: "انقر على **{think}** أو اضغط على <kbd>{ctrl}</kbd> + <kbd>{enter}</kbd>. تبقى الفكرة فوق رأسك حتى تتحرك.",
            },
        },
        emotes: {
            title: "تفاعل برمز تعبيري",
            open: "انقر على هذا الزر لرؤية رموزك التعبيرية.",
            pick: "اختر رمزًا تعبيريًا للتفاعل. المفاتيح من <kbd>{first}</kbd> إلى <kbd>{last}</kbd> تؤدي الغرض نفسه.",
            edit: "انقر على **{edit}** لاختيار أي رمز تعبيري آخر.",
        },
        companion: {
            title: "اصطحب رفيقًا معك",
            open: "هل تحب القطط والكلاب؟ افتح هذه القائمة لاختيار حيوان أليف.",
            text: "انقر على **{companion}** واختر رفيقك. سيتبع Woka الخاص بك أينما ذهبت.",
        },
        woka: {
            title: "غيّر مظهرك",
            open: "مظهر Woka الخاص بك ليس نهائيًا. افتح هذه القائمة لتغييره.",
            text: "انقر على **{woka}** في أي وقت تريد فيه مظهرًا جديدًا.",
        },
    },
} satisfies Translation["onboarding"];
