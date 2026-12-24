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
        inScreenShare: "Durante una pantalla compartida",
        inMapEditor: "En el editor de mapas",
        inUserList: "En la lista de usuarios",
        inChat: "En el chat",
        inWokaMenu: "Cuando haces clic en alguien en el mapa",
        inMeetingBar: "En la barra de la app de escritorio, mientras compartes tu pantalla",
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
            move: "Para moverte por el mapa, arrástralo con el botón central del ratón, o mantén pulsada la tecla <kbd>{space}</kbd> mientras haces clic y arrastras.",
        },
    },
    conversation: {
        background: {
            title: "Oculta lo que hay detrás de ti",
            open: "Haz clic en esta flecha para abrir los ajustes de tu cámara.",
            text: "Haz clic en **{background}** para desenfocar tu fondo o sustituirlo por una imagen.",
        },
        annotate: {
            title: "Dibuja en la pantalla compartida",
            text: "Haz clic en el lápiz para señalar algo o dibujar. Todos en la conversación lo ven en directo.",
        },
        desktopAnnotate: {
            title: "Dibuja sobre lo que compartes",
            text: "Haz clic en el lápiz para señalar algo o dibujar en tu pantalla: quienes miran lo ven en directo. Funciona en una pantalla completa: si compartes una ventana, elige una pantalla en **…** > **{switchShare}**.",
        },
        raiseHand: {
            title: "Pide la palabra",
            text: "Haz clic en este botón para levantar la mano sin interrumpir. Todos ven a quién le toca.",
            audience:
                "Haz clic en este botón para levantar la mano. La persona que habla la ve y puede darte la palabra.",
        },
        invite: {
            title: "¿Falta alguien?",
            open: "Haz clic aquí para ver quién está en esta conversación.",
            text: "Haz clic en **{invite}** y elige a alguien de la lista. Cuando acepte, vendrá hasta ti.",
        },
        recording: {
            title: "Guarda un registro de esta conversación",
            text: "Haz clic en este botón para grabarla. Se avisa a todos de que la grabación ha empezado.",
        },
        follow: {
            title: "Enseña el lugar a los demás",
            text: "Haz clic en este botón o pulsa {keys}. Quienes acepten caminarán contigo.",
            textWithoutKey: "Haz clic en este botón. Quienes acepten caminarán contigo.",
        },
        resize: {
            title: "Agranda los vídeos",
            text: "Arrastra este tirador hacia abajo para dar más espacio a los vídeos.",
        },
    },
    mapEditor: {
        selectObject: {
            title: "Los objetos pueden hacer más",
            text: "Haz clic en un objeto del mapa para añadirle un enlace, un archivo o un sonido.",
        },
        upload: {
            title: "Tus propias imágenes",
            text: "Pon tu logo, un póster o una foto en el mapa: suelta una imagen aquí o haz clic para elegir una.",
        },
        link: {
            title: "Abre un sitio web desde el mapa",
            text: "Haz clic aquí para que este objeto o esta zona abra un sitio web o un documento: una pizarra compartida, un formulario, tu intranet.",
        },
        file: {
            title: "Comparte un documento",
            text: "Haz clic aquí para que este objeto o esta zona abra un archivo, como un PDF o una imagen.",
        },
        sound: {
            title: "Añade un sonido",
            text: "Haz clic aquí para reproducir un sonido o música.",
        },
        searchable: {
            title: "Fácil de encontrar",
            text: "Activa esta opción para que se pueda encontrar este objeto o esta zona por su nombre en **{explore}**.",
        },
        areaTool: {
            title: "Crea lugares, no solo decoración",
            text: "Haz clic aquí, dibuja una zona en el mapa y elige lo que pasa en ella: una sala de reuniones, un escritorio, un rincón tranquilo…",
        },
        meetingRoom: {
            title: "Una sala de reuniones",
            open: "Haz clic aquí para convertir esta zona en una sala de reuniones: todos los que estén dentro se unen a la misma reunión, estén donde estén.",
            name: "Si quieres, ponle nombre a la sala. Las personas que estén en dos zonas distintas con el mismo nombre de sala participan en la misma reunión.",
            options: "Haz clic aquí para ver más opciones.",
            muted: "Útil en una sala de reuniones grande con muchos participantes: quienes se unen tienen el micrófono desactivado y no interrumpen a quien habla.",
        },
        desk: {
            title: "Escritorios para tu equipo",
            open: "Haz clic aquí para convertirla en un escritorio que alguien puede tener como propio. Si tienes un escritorio, se convierte en tu punto de partida.",
            claimMode:
                "**{dynamic}**: cualquiera con las etiquetas permitidas puede reclamarlo como suyo. **{static}**: tú eliges a quién pertenece.",
        },
        silent: {
            title: "Una zona tranquila",
            open: "Cuando alguien está en una zona silenciosa, nadie puede iniciar una conversación con esa persona dentro: se viene aquí para concentrarse.",
        },
        start: {
            title: "Dónde llega la gente",
            open: "Haz clic aquí para que la gente llegue a esta zona.",
            type: "**{default}**: la gente llega aquí al abrir el mapa. **{hash}**: solo quienes llegan por un enlace que termina en **#** y el nombre de esta zona, un enlace que compartes o la salida de otro mapa.",
            name: "Este es el nombre que va después del **#**, y el que ofrecen las salidas de otros mapas. Elige un nombre único, sin espacios.",
        },
        exit: {
            title: "Una puerta a otro mapa",
            open: "Haz clic aquí para llevar a la gente a otro mapa cuando entre.",
            map: "Elige el mapa al que van.",
            startArea: "Luego dónde llegan: su zona de inicio por defecto o una de sus zonas de inicio con nombre.",
        },
        tooltip: {
            title: "Un mensaje al entrar",
            open: "Haz clic aquí para mostrar información a quienes entran.",
            text: "Escríbela aquí. Elige cuánto tiempo se muestra, o déjala visible.",
        },
        focusable: {
            title: "Encuadra toda la zona",
            open: "Haz clic aquí para que la vista haga zoom sobre toda la zona cuando alguien entre: para un escenario o una mesa de reuniones.",
            margin: "Deja algo de espacio alrededor de la zona para que también se vean sus bordes.",
        },
        podium: {
            title: "Habla a toda una audiencia",
            open: "Haz clic aquí para convertirla en un podio: quien esté en él habla a todos los de su zona de audiencia correspondiente.",
            name: "Ponle un nombre. Luego haz clic en la zona de su audiencia en el mapa, o dibújala.",
            audience: "Haz clic aquí para convertir esta zona en la audiencia.",
            link: "Elige el podio en esta lista: todos los de esta zona oirán a quien esté en él.",
        },
        rights: {
            title: "Elige quién entra",
            open: "Haz clic aquí para elegir quién puede entrar en esta zona y quién puede modificarla.",
            edit: "**{edit}**: los miembros con una de estas etiquetas pueden colocar, cambiar o quitar objetos en esta zona, aunque normalmente no tengan acceso al editor de mapas.",
            access: "**{access}**: solo los miembros con una de estas etiquetas pueden entrar en la zona. Déjalo vacío para que pueda entrar todo el mundo.",
        },
    },
    chat: {
        add: {
            title: "Comparte más que palabras",
            open: "Haz clic aquí para ver qué más puedes compartir.",
            text: "Envía un archivo, inicia una encuesta o abre un documento o una pizarra compartidos con todos en esta conversación.",
            bubble: "Envía un archivo, inicia una encuesta, recoge las preguntas del grupo o abre un documento o una pizarra compartidos con todos los presentes.",
        },
        invitation: {
            title: "Alguien quiere chatear contigo",
            text: "Esta persona quiere escribirte. Haz clic en **{accept}** para leer sus mensajes y responder: la conversación se guarda en tu chat. Haz clic en ✕ para rechazarla.",
        },
        directMessage: {
            title: "Escribe a quien quieras",
            userList:
                "Haz clic aquí para iniciar una conversación con esta persona. A diferencia del chat de una burbuja, se guarda: podréis encontrarla más tarde en el chat.",
            wokaMenu:
                "Haz clic en **{sendMessage}** para iniciar una conversación con esta persona. A diferencia del chat de una burbuja, se guarda: podréis encontrarla más tarde en el chat.",
        },
        createRoom: {
            title: "Inicia una conversación",
            open: "Haz clic aquí para iniciar una nueva conversación.",
            text: "**{createRoom}** para un tema o un equipo: a diferencia del chat de una burbuja, sus mensajes se guardan. **{createFolder}** para agrupar conversaciones.",
        },
        mute: {
            title: "¿Una conversación muy activa?",
            open: "Una conversación te envía muchas notificaciones. Haz clic aquí para abrirla.",
            panel: "Haz clic aquí para desactivar sus notificaciones.",
            text: "Haz clic en **{mute}**: sus mensajes se quedan aquí, sin notificaciones.",
        },
        inviteMembers: {
            title: "Invita a más gente",
            open: "Haz clic aquí para ver quién está en esta conversación.",
            text: "Haz clic en **{invite}** para añadir personas.",
        },
        phone: {
            title: "Tus mensajes en tu teléfono",
            open: "Abre los ajustes del chat.",
            advanced: "Haz clic en **{advanced}** para ver la dirección de tu servidor de chat.",
            text: "Instala Element en tu teléfono y luego inicia sesión en este servidor. Consulta la [documentación completa]({url}).",
        },
    },
    navigation: {
        openMenu: "Haz clic aquí para abrir el menú **{menu}**.",
        talkTo: {
            title: "Ve a ver a alguien",
            open: "Haz clic en ⋯ junto al nombre de alguien.",
            text: "**{talkTo}** te lleva hasta esa persona. **{locate}** te muestra dónde está.",
        },
        invite: {
            title: "Pide a alguien que se una a ti",
            open: "Haz clic en el nombre de alguien para verlo en el mapa y abrir su menú.",
            text: "Haz clic en **{invite}**: recibirá una notificación y, si acepta, vendrá hasta ti.",
        },
        walkToDesk: {
            title: "De vuelta a tu escritorio",
            text: "Haz clic en **{desk}** o pulsa {keys} para volver a tu escritorio desde cualquier lugar.",
            textWithoutKey: "Haz clic en **{desk}** para volver a tu escritorio desde cualquier lugar.",
        },
        shareLink: {
            title: "Haz que alguien venga hasta ti",
            open: "Haz clic en **{share}** para obtener un enlace a este mapa.",
            text: "Activa esta opción antes de copiar el enlace: quien lo abra irá directamente hasta ti.",
        },
        explorerSearch: {
            title: "Encuentra un lugar",
            open: "Haz clic aquí para explorar este mapa.",
            text: "Escribe el nombre de una sala o de un objeto para encontrarlo en el mapa.",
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
    worldAdmin: {
        openTab: "Abre los ajustes de **{tab}**.",
        announcement: {
            title: "Enviar un anuncio",
            open: "Escribe a todos a la vez: haz clic aquí para enviar un anuncio.",
            audience: "Elige quién lo recibe: las personas de esta sala o todas las salas del mundo.",
            place: "Para reunir a la gente, elige una zona con nombre: el anuncio tendrá un botón que los lleva allí.",
        },
        goLive: {
            title: "Habla a todos",
            open: "Haz clic aquí para hablar a todos a la vez con el megáfono, estén donde estén en el mapa.",
            start: "Emite en directo cuando estés listo: todos los que aparecen en **{whoHears}** te ven y te oyen. Basta con un micrófono, la cámara es opcional.",
        },
        megaphoneSetup: {
            title: "Configura el megáfono",
            open: "¿Quieres dirigirte a todos a la vez, para una reunión general o un evento? Haz clic aquí para configurar el megáfono.",
            enable: "Activa el megáfono.",
            scope: "Elige quién oye una emisión: las personas de esta sala o de todas las salas del mundo.",
            rights: "Elige quién puede emitir en directo. Si lo dejas vacío, puede cualquiera: añade una etiqueta, **admin** por ejemplo, para reservarlo a quienes la tengan. Luego guarda: **{goLive}** aparece en su menú **{menu}**.",
        },
        recordingSettings: {
            title: "Elige quién puede grabar",
            open: "Haz clic aquí para elegir quién puede grabar conversaciones en esta sala.",
            rights: "Por ahora, cualquier persona conectada puede grabar una conversación. Añade una etiqueta, **admin** por ejemplo, para reservar la grabación a quienes la tengan, y luego guarda.",
        },
    },
    app: {
        allSettings: "Haz clic en **{settings}**.",
        awayMode: {
            title: "Sigue visible desde otra ventana",
            open: "Mientras estabas en otra ventana, tu cámara estaba apagada: es el modo no presente. Abre este menú para cambiarlo.",
            camera: "Activa esto: tu cámara sigue encendida cuando cambias a otra ventana, y quienes pasan siguen viéndote.",
        },
        notifications: {
            title: "Entérate cuando alguien te escribe",
            open: "Llegaron mensajes mientras estabas en otra ventana. Abre este menú para recibir avisos la próxima vez.",
            switch: "Activa esto y luego permite las notificaciones en tu navegador: sabrás cuándo alguien te escribe o viene a hablar contigo, incluso en otra pestaña.",
        },
        desktop: {
            title: "Consigue la aplicación de escritorio",
            text: "WorkAdventure tiene su propia aplicación para tu ordenador. Una miniventana mantiene a tus compañeros a la vista mientras trabajas en otras aplicaciones, puedes hacer anotaciones en tus pantallas compartidas y puede iniciarse con tu ordenador.\n\n[Descargar la aplicación de escritorio]({url})",
        },
        blockAmbient: {
            title: "El sonido de este lugar",
            volume: "Este lugar reproduce música o sonido. Bájalo aquí, o haz clic en el altavoz para silenciarlo. Para no oír nunca los sonidos ambientales ni la música, activa **{block}** en **{settings}**.",
        },
    },
} satisfies Translation["onboarding"];
