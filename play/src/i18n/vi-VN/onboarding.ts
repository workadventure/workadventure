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
        inMapEditor: "Trong trình chỉnh sửa bản đồ",
        inUserList: "Trong danh sách người dùng",
        inChat: "Trong khung chat",
        inWokaMenu: "Khi bạn nhấp vào ai đó trên bản đồ",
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
};

export default onboarding;
