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
