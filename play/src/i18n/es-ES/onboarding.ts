import type { Translation } from "../i18n-types";

export default {
    welcome: {
        title: "¡Bienvenido a {worldName}! 🚀",
        description:
            "Prepárate para explorar un mundo virtual donde puedes moverte, chatear con otros y colaborar en tiempo real. ¡Hagamos un recorrido rápido para ayudarte a comenzar!",
    },
    movement: {
        title: "Moverse",
        descriptionDesktop:
            "Usa las teclas de flecha o WASD para mover tu personaje. También puedes hacer clic derecho para moverte. ¡Prueba a moverte ahora!",
        descriptionTouch: "Toca el mapa para ir allí y arrastra para mirar a tu alrededor. ¡Prueba a moverte ahora!",
        next: "Siguiente",
    },
    communication: {
        title: "Burbujas de comunicación",
        description:
            "Cuando te acerques a otros jugadores, entrarás automáticamente en una burbuja de comunicación. ¡Puedes chatear con otros en la misma burbuja!",
    },
    lockBubble: {
        title: "Bloquear tu conversación",
        description:
            "Haz clic en el botón de bloqueo para evitar que otros se unan a tu burbuja de conversación. ¡Es útil para discusiones privadas!",
    },
    screenSharing: {
        title: "Compartir tu pantalla",
        description:
            "Comparte tu pantalla con otros en tu burbuja de conversación. ¡Perfecto para presentaciones y colaboración!",
    },
    pictureInPicture: {
        title: "Imagen en imagen",
        description:
            "Usa el modo Imagen en imagen para mantener las videollamadas visibles mientras navegas por el mapa. ¡Genial para multitarea!",
    },
    complete: {
        title: "¡Ya estás listo! 🎉",
        description:
            "¡Has aprendido los conceptos básicos de {worldName}! Siéntete libre de explorar, conocer nuevas personas y divertirte. Siempre puedes acceder a la ayuda desde el menú si la necesitas.",
    },
    tips: {
        label: "Consejo",
        next: "Siguiente",
        previous: "Anterior",
        gotIt: "Entendido",
        close: "Cerrar",
        stopShowing: "No mostrar más consejos",
        restartTutorial: "Reiniciar el tutorial",
        showMe: "Muéstrame",
        notNow: "Ahora no",
    },
    help: {
        inConversation: "Durante una conversación",
        inMapEditor: "En el editor de mapas",
        notHere: "No disponible aquí ahora mismo",
        remindMe: "Recuérdamelo",
        showTips: "Mostrar consejos automáticamente",
        groups: {
            world: "Este mundo",
            tutorial: "Primera visita",
            announcement: "Novedades",
            conversation: "Conversaciones",
            chat: "Chat",
            presence: "Estado y expresión",
            mapEditor: "Editor de mapa",
            navigation: "Encontrar personas y lugares",
            worldAdmin: "Herramientas de administración del mundo",
            app: "Aplicación y ajustes",
        },
        unseen: "{count} nuevos",
    },
    releaseNotes: {
        title: "Novedades de WorkAdventure {version}",
    },
    mapEditorTour: {
        title: "Coloca muebles con el editor de mapas",
        openMenu: {
            title: "Haz tuyo este lugar",
            text: "Puedes modificar este mapa. Abre el menú **{menu}** para empezar.",
        },
        openEditor: "Haz clic en **{editor}**.",
        placeObject: {
            title: "Coloca muebles",
            text: "Elige un objeto de esta lista y haz clic en el mapa para colocarlo.",
        },
    },
    presence: {
        status: {
            title: "¿Necesitas concentrarte?",
            open: "Abre este menú para cambiar tu estado.",
            text: "Haz clic en **{doNotDisturb}**. ¡Ya nadie podrá iniciar una conversación contigo!",
        },
        sayThink: {
            title: "Decir o pensar algo",
            open: "Haz clic en este botón para escribir un mensaje sobre tu Woka.",
            say: {
                title: "Di algo sin micrófono",
                text: "Haz clic en **{say}**, o pulsa <kbd>{enter}</kbd>, y escribe. Todos los que ven tu Woka pueden leerlo.",
            },
            think: {
                title: "Deja un pensamiento",
                text: "Haz clic en **{think}**, o pulsa <kbd>{ctrl}</kbd> + <kbd>{enter}</kbd>. Un pensamiento permanece sobre tu cabeza hasta que te mueves.",
            },
        },
        emotes: {
            title: "Reacciona con un emoticono",
            open: "Haz clic en este botón para ver tus emoticonos.",
            pick: "Elige un emoticono para reaccionar. Las teclas <kbd>{first}</kbd> a <kbd>{last}</kbd> hacen lo mismo.",
            edit: "Haz clic en **{edit}** para elegir cualquier otro emoticono.",
        },
        companion: {
            title: "Llévate un compañero",
            open: "¿Te gustan los gatos y los perros? Abre este menú para elegir una mascota.",
            text: "Haz clic en **{companion}** y elige el tuyo. Sigue a tu Woka a todas partes.",
        },
        woka: {
            title: "Cambia tu aspecto",
            open: "El aspecto de tu Woka no es definitivo. Abre este menú para cambiarlo.",
            text: "Haz clic en **{woka}** siempre que quieras cambiar de aspecto.",
        },
    },
} satisfies Translation["onboarding"];
