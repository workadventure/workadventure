import type { DeepPartial } from "../DeepPartial";
import type { Translation } from "../i18n-types";

const onboarding: DeepPartial<Translation["onboarding"]> = {
    welcome: {
        title: "Chào mừng đến với {worldName}! 🚀",
        description:
            "Hãy sẵn sàng khám phá một thế giới ảo nơi bạn có thể di chuyển, trò chuyện và cộng tác theo thời gian thực. Cùng làm một vòng tham quan nhanh để bắt đầu nhé!",
    },
    movement: {
        title: "Di chuyển",
        descriptionDesktop:
            "Dùng các phím mũi tên hoặc WASD để di chuyển nhân vật trên bản đồ. Bạn cũng có thể bấm chuột phải để di chuyển. Thử di chuyển ngay nào!",
        descriptionTouch: "Chạm vào bản đồ để đi đến đó, và kéo để nhìn xung quanh. Thử di chuyển ngay nào!",
        next: "Tiếp theo",
    },
    communication: {
        title: "Bong bóng trò chuyện",
        description:
            "Khi lại gần người chơi khác, bạn sẽ tự động vào một bong bóng trò chuyện. Bạn có thể trò chuyện với những người trong cùng bong bóng!",
    },
    lockBubble: {
        title: "Khóa cuộc trò chuyện của bạn",
        description:
            "Bấm nút khóa để ngăn người khác tham gia bong bóng trò chuyện của bạn. Rất hữu ích cho các cuộc thảo luận riêng tư!",
    },
    screenSharing: {
        title: "Chia sẻ màn hình của bạn",
        description:
            "Chia sẻ màn hình với những người trong bong bóng trò chuyện của bạn. Hoàn hảo cho thuyết trình và cộng tác!",
    },
    pictureInPicture: {
        title: "Hình trong hình",
        description:
            "Dùng chế độ hình trong hình để giữ cuộc gọi video hiển thị trong khi bạn di chuyển trên bản đồ. Tuyệt vời để làm nhiều việc cùng lúc!",
    },
    complete: {
        title: "Bạn đã sẵn sàng! 🎉",
        description:
            "Bạn đã nắm được những điều cơ bản của {worldName}! Hãy thoải mái khám phá, gặp gỡ mọi người và vui chơi. Bạn luôn có thể mở phần trợ giúp từ menu khi cần.",
    },
    tips: {
        label: "Mẹo",
        next: "Tiếp",
        previous: "Trước",
        gotIt: "Đã hiểu",
        close: "Đóng",
        stopShowing: "Ngừng hiển thị mẹo",
        restartTutorial: "Bắt đầu lại hướng dẫn",
        showMe: "Cho tôi xem",
        notNow: "Để sau",
    },
    help: {
        inConversation: "Trong một cuộc trò chuyện",
        inScreenShare: "Trong khi chia sẻ màn hình",
        inMapEditor: "Trong trình chỉnh sửa bản đồ",
        inUserList: "Trong danh sách người dùng",
        inChat: "Trong khung chat",
        inWokaMenu: "Khi bạn nhấp vào ai đó trên bản đồ",
        inMeetingBar: "Trên thanh của ứng dụng máy tính, khi bạn chia sẻ màn hình",
        notHere: "Hiện không khả dụng ở đây",
        remindMe: "Nhắc tôi",
        showTips: "Tự động hiển thị mẹo",
        groups: {
            world: "Thế giới này",
            tutorial: "Lần ghé thăm đầu tiên",
            announcement: "Có gì mới",
            conversation: "Cuộc trò chuyện",
            chat: "Trò chuyện",
            presence: "Trạng thái và biểu cảm",
            mapEditor: "Trình chỉnh sửa bản đồ",
            navigation: "Tìm người và địa điểm",
            worldAdmin: "Công cụ quản trị thế giới",
            app: "Ứng dụng và cài đặt",
        },
        unseen: "{count} mục mới",
    },
    releaseNotes: {
        title: "Có gì mới trong WorkAdventure {version}",
    },
    mapEditorTour: {
        title: "Đặt đồ nội thất bằng trình chỉnh sửa bản đồ",
        openMenu: {
            title: "Biến nơi này thành của bạn",
            text: "Bạn có thể chỉnh sửa bản đồ này. Mở menu **{menu}** để bắt đầu.",
        },
        openEditor: "Nhấp vào **{editor}**.",
        placeObject: {
            title: "Đặt đồ nội thất",
            text: "Chọn một đối tượng trong danh sách này, rồi nhấp vào bản đồ để đặt nó.",
            move: "Để xem quanh bản đồ, hãy kéo bằng nút chuột giữa, hoặc giữ <kbd>{space}</kbd> trong khi nhấp và kéo.",
        },
    },
    conversation: {
        background: {
            title: "Ẩn những gì phía sau bạn",
            open: "Nhấp vào mũi tên này để mở cài đặt camera.",
            text: "Nhấp vào **{background}** để làm mờ nền của bạn hoặc thay bằng một hình ảnh.",
        },
        annotate: {
            title: "Vẽ lên màn hình được chia sẻ",
            text: "Nhấp vào bút chì để chỉ vào thứ gì đó hoặc vẽ. Mọi người trong cuộc trò chuyện đều thấy ngay lập tức.",
        },
        desktopAnnotate: {
            title: "Vẽ lên nội dung bạn chia sẻ",
            text: "Nhấp vào bút chì để chỉ vào thứ gì đó hoặc vẽ lên màn hình của bạn: người xem thấy trực tiếp. Tính năng này hoạt động trên toàn màn hình: nếu bạn chia sẻ một cửa sổ, hãy chọn một màn hình trong **…** > **{switchShare}**.",
        },
        raiseHand: {
            title: "Xin phát biểu",
            text: "Nhấp vào nút này để giơ tay mà không ngắt lời ai. Mọi người đều thấy đến lượt ai.",
            audience:
                "Nhấp vào nút này để giơ tay. Người đang phát biểu sẽ thấy và có thể trao quyền phát biểu cho bạn.",
        },
        invite: {
            title: "Thiếu ai đó?",
            open: "Nhấp vào đây để xem ai đang ở trong cuộc trò chuyện này.",
            text: "Nhấp vào **{invite}** và chọn một người trong danh sách. Khi chấp nhận, họ sẽ đi đến chỗ bạn.",
        },
        recording: {
            title: "Lưu lại cuộc trò chuyện này",
            text: "Nhấp vào nút này để ghi lại. Mọi người đều được báo rằng việc ghi đã bắt đầu.",
        },
        follow: {
            title: "Dẫn mọi người đi tham quan",
            text: "Nhấp vào nút này hoặc nhấn {keys}. Những ai chấp nhận sẽ đi cùng bạn.",
            textWithoutKey: "Nhấp vào nút này. Những ai chấp nhận sẽ đi cùng bạn.",
        },
        resize: {
            title: "Phóng to video",
            text: "Kéo tay cầm này xuống để video có thêm không gian.",
        },
    },
    mapEditor: {
        selectObject: {
            title: "Đối tượng làm được nhiều hơn",
            text: "Nhấp vào một đối tượng trên bản đồ để gắn cho nó một liên kết, một tệp hoặc một âm thanh.",
        },
        upload: {
            title: "Hình ảnh của riêng bạn",
            text: "Đặt logo, áp phích hoặc ảnh của bạn lên bản đồ: thả một hình ảnh vào đây, hoặc nhấp để chọn.",
        },
        link: {
            title: "Mở trang web từ bản đồ",
            text: "Nhấp vào đây để đối tượng hoặc khu vực này mở một trang web hoặc tài liệu: bảng dùng chung, biểu mẫu, mạng nội bộ của bạn.",
        },
        file: {
            title: "Chia sẻ tài liệu",
            text: "Nhấp vào đây để đối tượng hoặc khu vực này mở một tệp, chẳng hạn PDF hoặc hình ảnh.",
        },
        sound: {
            title: "Thêm âm thanh",
            text: "Nhấp vào đây để phát âm thanh hoặc nhạc.",
        },
        searchable: {
            title: "Dễ tìm",
            text: "Bật tùy chọn này để có thể tìm đối tượng hoặc khu vực này theo tên trong **{explore}**.",
        },
        areaTool: {
            title: "Tạo nơi chốn, không chỉ trang trí",
            text: "Nhấp vào đây, rồi vẽ một khu vực trên bản đồ và chọn điều gì xảy ra trong đó: phòng họp, bàn làm việc, góc yên tĩnh…",
        },
        meetingRoom: {
            title: "Phòng họp",
            open: "Nhấp vào đây để biến khu vực này thành phòng họp: mọi người bên trong cùng tham gia một cuộc họp, dù đứng ở đâu.",
            name: "Bạn có thể đặt tên cho phòng. Những người ở hai khu vực khác nhau có cùng tên phòng sẽ ở chung một cuộc họp.",
            options: "Nhấp vào đây để xem thêm tùy chọn.",
            muted: "Hữu ích trong phòng họp lớn có nhiều người tham gia: người vào phòng sẽ tắt micro và không làm gián đoạn người đang nói.",
        },
        desk: {
            title: "Bàn làm việc cho nhóm của bạn",
            open: "Nhấp vào đây để biến nó thành bàn làm việc mà một người có thể sở hữu. Khi bạn có bàn làm việc, đó sẽ là điểm xuất phát của bạn.",
            claimMode:
                "**{dynamic}**: bất kỳ ai có thẻ được cho phép đều có thể nhận làm của mình. **{static}**: bạn chọn chủ sở hữu.",
        },
        silent: {
            title: "Một vùng yên tĩnh",
            open: "Khi ai đó ở trong khu vực yên lặng, không ai có thể bắt đầu cuộc trò chuyện với họ trong đó: mọi người đến đây để tập trung.",
        },
        start: {
            title: "Nơi mọi người đến",
            open: "Nhấp vào đây để mọi người đến khu vực này.",
            type: "**{default}**: mọi người đến đây khi mở bản đồ. **{hash}**: chỉ những người vào bằng liên kết kết thúc bằng **#** và tên của khu vực này, như liên kết bạn chia sẻ hoặc lối ra của một bản đồ khác.",
            name: "Đây là tên đứng sau **#**, và là tên mà lối ra của các bản đồ khác cho chọn. Hãy đặt tên duy nhất, không có khoảng trắng.",
        },
        exit: {
            title: "Cánh cửa sang bản đồ khác",
            open: "Nhấp vào đây để đưa mọi người sang bản đồ khác khi họ bước vào.",
            map: "Chọn bản đồ họ sẽ đến.",
            startArea: "Sau đó chọn nơi họ đến: khu vực bắt đầu mặc định, hoặc một khu vực bắt đầu có tên.",
        },
        tooltip: {
            title: "Lời nhắn khi bước vào",
            open: "Nhấp vào đây để hiển thị thông tin cho người bước vào.",
            text: "Viết nội dung ở đây. Chọn thời gian hiển thị trên màn hình, hoặc để nó luôn hiển thị.",
        },
        focusable: {
            title: "Hiển thị toàn bộ khu vực",
            open: "Nhấp vào đây để khung nhìn thu phóng hiển thị toàn bộ khu vực khi có người bước vào: dành cho sân khấu hoặc bàn họp.",
            margin: "Chừa một chút khoảng trống quanh khu vực để các cạnh cũng được hiển thị.",
        },
        podium: {
            title: "Nói với cả khán giả",
            open: "Nhấp vào đây để biến nó thành bục phát biểu: ai đứng trên đó sẽ nói với mọi người trong khu vực khán giả tương ứng.",
            name: "Đặt tên cho nó. Sau đó nhấp vào khu vực khán giả trên bản đồ, hoặc vẽ một khu vực mới.",
            audience: "Nhấp vào đây để biến khu vực này thành khán giả.",
            link: "Chọn bục phát biểu trong danh sách này: mọi người trong khu vực này sẽ nghe được người đứng trên đó.",
        },
        rights: {
            title: "Chọn ai được vào",
            open: "Nhấp vào đây để chọn ai có thể vào khu vực này, và ai có thể thay đổi nó.",
            edit: "**{edit}**: thành viên có một trong các thẻ này có thể đặt, thay đổi hoặc xóa đối tượng trong khu vực này, ngay cả khi bình thường họ không dùng được trình chỉnh sửa bản đồ.",
            access: "**{access}**: chỉ thành viên có một trong các thẻ này mới vào được khu vực. Để trống để ai cũng vào được.",
        },
    },
    chat: {
        add: {
            title: "Chia sẻ nhiều hơn lời nói",
            open: "Nhấp vào đây để xem bạn còn có thể chia sẻ gì.",
            text: "Gửi tệp, tạo bình chọn, hoặc mở tài liệu hay bảng trắng dùng chung với mọi người trong cuộc thảo luận này.",
            bubble: "Gửi tệp, tạo bình chọn, thu thập câu hỏi của nhóm, hoặc mở tài liệu hay bảng trắng dùng chung với mọi người ở đây.",
        },
        invitation: {
            title: "Có người muốn trò chuyện với bạn",
            text: "Người này muốn nhắn tin cho bạn. Nhấp vào **{accept}** để đọc tin nhắn và trả lời: cuộc trò chuyện được lưu lại trong khung chat của bạn. Nhấp vào ✕ để từ chối.",
        },
        directMessage: {
            title: "Nhắn tin cho bất kỳ ai",
            userList:
                "Nhấp vào đây để bắt đầu trò chuyện với người này. Khác với chat trong bong bóng, cuộc trò chuyện được lưu lại: sau này cả hai bạn đều tìm thấy nó trong khung chat.",
            wokaMenu:
                "Nhấp vào **{sendMessage}** để bắt đầu trò chuyện với người này. Khác với chat trong bong bóng, cuộc trò chuyện được lưu lại: sau này cả hai bạn đều tìm thấy nó trong khung chat.",
        },
        createRoom: {
            title: "Bắt đầu một cuộc thảo luận",
            open: "Nhấp vào đây để bắt đầu một cuộc thảo luận mới.",
            text: "**{createRoom}** cho một chủ đề hoặc một nhóm: khác với chat trong bong bóng, tin nhắn được lưu lại. **{createFolder}** để gom các cuộc thảo luận.",
        },
        mute: {
            title: "Một cuộc thảo luận quá sôi nổi?",
            open: "Một cuộc thảo luận gửi cho bạn rất nhiều thông báo. Nhấp vào đây để mở nó.",
            panel: "Nhấp vào đây để tắt thông báo của nó.",
            text: "Nhấp vào **{mute}**: tin nhắn vẫn ở đây, nhưng không còn thông báo.",
        },
        inviteMembers: {
            title: "Mời thêm người",
            open: "Nhấp vào đây để xem ai đang tham gia cuộc thảo luận này.",
            text: "Nhấp vào **{invite}** để thêm người.",
        },
        phone: {
            title: "Tin nhắn trên điện thoại của bạn",
            open: "Mở phần cài đặt chat.",
            advanced: "Nhấp vào **{advanced}** để xem địa chỉ máy chủ chat của bạn.",
            text: "Cài đặt Element trên điện thoại, rồi đăng nhập vào máy chủ này. Xem [tài liệu đầy đủ]({url}).",
        },
    },
    navigation: {
        openMenu: "Nhấp vào đây để mở menu **{menu}**.",
        talkTo: {
            title: "Đi gặp ai đó",
            open: "Nhấp vào ⋯ bên cạnh tên của một người.",
            text: "**{talkTo}** đưa bạn đi đến chỗ họ. **{locate}** cho bạn thấy họ đang ở đâu.",
        },
        invite: {
            title: "Mời ai đó đến với bạn",
            open: "Nhấp vào tên của một người để xem họ trên bản đồ và mở menu của họ.",
            text: "Nhấp vào **{invite}**: họ sẽ nhận được thông báo, và nếu chấp nhận, họ sẽ đi đến chỗ bạn.",
        },
        walkToDesk: {
            title: "Trở về bàn làm việc của bạn",
            text: "Nhấp vào **{desk}** hoặc nhấn {keys} để trở về bàn làm việc của bạn từ bất cứ đâu.",
            textWithoutKey: "Nhấp vào **{desk}** để trở về bàn làm việc của bạn từ bất cứ đâu.",
        },
        shareLink: {
            title: "Đưa ai đó đến chỗ bạn",
            open: "Nhấp vào **{share}** để lấy liên kết đến bản đồ này.",
            text: "Bật tùy chọn này trước khi sao chép liên kết: ai mở liên kết sẽ đi thẳng đến chỗ bạn.",
        },
        explorerSearch: {
            title: "Tìm một địa điểm",
            open: "Nhấp vào đây để khám phá bản đồ này.",
            text: "Nhập tên của một phòng hoặc một đồ vật để tìm nó trên bản đồ.",
        },
    },
    presence: {
        status: {
            title: "Cần tập trung?",
            open: "Mở menu này để thay đổi trạng thái của bạn.",
            text: "Nhấp vào **{doNotDisturb}**. Sẽ không còn ai có thể bắt đầu trò chuyện với bạn nữa!",
        },
        sayThink: {
            title: "Nói hoặc nghĩ điều gì đó",
            open: "Nhấp vào nút này để viết tin nhắn phía trên Woka của bạn.",
            say: {
                title: "Nói mà không cần micrô",
                text: "Nhấp vào **{say}**, hoặc nhấn <kbd>{enter}</kbd>, rồi nhập nội dung. Mọi người nhìn thấy Woka của bạn đều có thể đọc được.",
            },
            think: {
                title: "Để lại một suy nghĩ",
                text: "Nhấp vào **{think}**, hoặc nhấn <kbd>{ctrl}</kbd> + <kbd>{enter}</kbd>. Suy nghĩ sẽ ở trên đầu bạn cho đến khi bạn di chuyển.",
            },
        },
        emotes: {
            title: "Phản ứng bằng biểu cảm",
            open: "Nhấp vào nút này để xem các biểu cảm của bạn.",
            pick: "Chọn một biểu cảm để phản ứng. Các phím từ <kbd>{first}</kbd> đến <kbd>{last}</kbd> cũng có tác dụng tương tự.",
            edit: "Nhấp vào **{edit}** để chọn bất kỳ biểu cảm nào khác.",
        },
        companion: {
            title: "Mang theo một thú đồng hành",
            open: "Bạn yêu mèo và chó? Mở menu này để chọn một thú cưng.",
            text: "Nhấp vào **{companion}** và chọn thú đồng hành của bạn. Nó sẽ theo Woka của bạn đi khắp nơi.",
        },
        woka: {
            title: "Thay đổi diện mạo",
            open: "Diện mạo Woka của bạn không cố định. Mở menu này để thay đổi.",
            text: "Nhấp vào **{woka}** bất cứ khi nào bạn muốn có diện mạo mới.",
        },
    },
    worldAdmin: {
        openTab: "Mở phần cài đặt **{tab}**.",
        announcement: {
            title: "Gửi thông báo",
            open: "Viết cho mọi người cùng lúc: nhấp vào đây để gửi thông báo.",
            audience: "Chọn ai nhận được: những người trong phòng này, hoặc mọi phòng của thế giới.",
            place: "Để tập hợp mọi người, hãy chọn một khu vực có tên: thông báo sẽ có một nút đưa họ đến đó.",
        },
        goLive: {
            title: "Nói với mọi người",
            open: "Nhấp vào đây để nói với mọi người cùng lúc bằng loa phóng thanh, dù họ ở đâu trên bản đồ.",
            start: "Phát trực tiếp khi bạn sẵn sàng: mọi người dưới **{whoHears}** đều thấy và nghe bạn. Chỉ cần micrô là đủ, camera là tùy chọn.",
        },
        megaphoneSetup: {
            title: "Thiết lập loa phóng thanh",
            open: "Bạn muốn nói với mọi người cùng lúc, cho một buổi họp toàn thể hay một sự kiện? Nhấp vào đây để thiết lập loa phóng thanh.",
            enable: "Bật loa phóng thanh.",
            scope: "Chọn ai nghe được buổi phát trực tiếp: những người trong phòng này, hoặc trong mọi phòng của thế giới.",
            rights: "Chọn ai có thể phát trực tiếp. Để trống thì ai cũng có thể: thêm một thẻ, ví dụ **admin**, để chỉ dành cho họ. Sau đó lưu lại: **{goLive}** sẽ hiện trong menu **{menu}** của họ.",
        },
        recordingSettings: {
            title: "Chọn ai có thể ghi hình",
            open: "Nhấp vào đây để chọn ai có thể ghi hình các cuộc trò chuyện trong phòng này.",
            rights: "Hiện tại, bất kỳ ai đã đăng nhập đều có thể ghi hình một cuộc trò chuyện. Thêm một thẻ, ví dụ **admin**, để chỉ họ mới được ghi hình, rồi lưu lại.",
        },
    },
    app: {
        allSettings: "Nhấp vào **{settings}**.",
        awayMode: {
            title: "Vẫn hiển thị khi ở cửa sổ khác",
            open: "Khi bạn ở cửa sổ khác, camera của bạn đã tắt: đó là chế độ vắng mặt. Mở menu này để thay đổi.",
            camera: "Bật mục này: camera của bạn vẫn bật khi bạn chuyển sang cửa sổ khác, và người đi ngang qua vẫn thấy bạn.",
        },
        notifications: {
            title: "Biết khi có người nhắn cho bạn",
            open: "Có tin nhắn đến khi bạn ở cửa sổ khác. Mở menu này để nhận thông báo vào lần sau.",
            switch: "Bật mục này, rồi cho phép thông báo trong trình duyệt: bạn sẽ biết khi có người nhắn cho bạn hoặc đến nói chuyện với bạn, kể cả khi ở thẻ khác.",
        },
        desktop: {
            title: "Tải ứng dụng máy tính",
            text: "WorkAdventure có ứng dụng riêng cho máy tính của bạn. Một cửa sổ thu nhỏ giúp bạn luôn thấy đồng nghiệp trong khi làm việc trên các ứng dụng khác, bạn có thể chú thích trên màn hình đang chia sẻ và ứng dụng có thể khởi động cùng máy tính.\n\n[Tải ứng dụng máy tính]({url})",
        },
        blockAmbient: {
            title: "Âm thanh của nơi này",
            volume: "Nơi này đang phát nhạc hoặc âm thanh. Giảm âm lượng ở đây, hoặc nhấp vào loa để tắt tiếng. Để không bao giờ nghe âm thanh môi trường và nhạc, hãy bật **{block}** trong **{settings}**.",
        },
    },
};

export default onboarding;
