import type { Help } from "./types.ts";

export const SERVERS: Record<string, Help> = {
  PinDMs: {
    group: "servers",
    en: "Right-click a DM or a group chat: all lines are in one **{:menu-pin-dms}** submenu. Pinned DMs stand on top, in up to 15 categories with a name and a colour. A click on a category's header folds or opens it. A DM you closed comes back while it is pinned; a group you left does not. DMs cannot be reordered inside a category, and an empty category has no header. If the headers make trouble, switch them off in the settings.",
    ru: "Щёлкните ЛС или группу правой кнопкой: все пункты лежат в подменю **{:menu-pin-dms}**. Закреплённые ЛС стоят сверху, до 15 категорий с именем и цветом. Щелчок по заголовку сворачивает или раскрывает категорию. Закрытый ЛС возвращается, пока закреплён, а группа, из которой вы вышли, не возвращается. Порядок внутри категории не меняется, у пустой категории заголовка нет. Если заголовки мешают, их можно выключить в настройках.",
    tr: "Bir DM'e veya gruba sağ tıkla: tüm satırlar tek bir **{:menu-pin-dms}** alt menüsündedir. Sabitlenen DM'ler, adı ve rengi olan en çok 15 kategoride üstte durur. Kategori başlığına tıklamak onu kapatır veya açar. Kapattığın DM sabitliyken geri gelir; ayrıldığın grup gelmez. Kategori içinde sıralama değiştirilemez, boş kategorinin başlığı olmaz. Başlıklar sorun çıkarırsa ayarlardan kapat.",
  },
  ReadAllNotificationsButton: {
    group: "servers",
    en: "The double check mark on a small tab under Home, or `/phoecord readall`, marks everything as read: server channels, threads, DMs and group DMs. Turn off **{:setting-tucked}** to get a whole button instead. With more than 100 unread the requests go out one after another. After you switch it on, restart Discord (or press Ctrl+R) so it learns what is unread.",
    ru: "Двойная галочка на маленькой вкладке под «Домой» или `/phoecord readall` отмечает прочитанным всё: каналы серверов, ветки, ЛС и группы. Отключите **{:setting-tucked}**, чтобы вместо вкладки была большая кнопка. Если непрочитанного больше 100, запросы уходят один за другим. После включения перезапустите Discord (или нажмите Ctrl+R), чтобы плагин узнал, что не прочитано.",
    tr: "Ana Sayfa'nın altındaki küçük sekmede duran çift onay işareti veya `/phoecord readall` her şeyi okundu yapar: sunucu kanalları, alt başlıklar, DM'ler ve gruplar. Sekme yerine büyük düğme istersen **{:setting-tucked}** ayarını kapat. 100'den fazla okunmamış varsa istekler art arda gider. Açtıktan sonra neyin okunmadığını öğrenmesi için Discord'u yeniden başlat (veya Ctrl+R'ye bas).",
  },
  MemberCount: {
    group: "servers",
    en: "Point at a server in the list: its tooltip has the number of people online and in all. `/phoecord members` prints them for the open server. On servers with over 1000 people the online number is left out when Discord does not give it.",
    ru: "Наведите мышь на сервер в списке: в подсказке есть число людей в сети и всего. `/phoecord members` выводит их для открытого сервера. На серверах, где больше 1000 человек, числа в сети нет, если Discord его не отдаёт.",
    tr: "Listedeki bir sunucunun üzerine gel: ipucunda çevrimiçi ve toplam kişi sayısı vardır. `/phoecord members` açık sunucu için yazar. 1000'den fazla kişinin olduğu sunucularda Discord vermezse çevrimiçi sayısı gösterilmez.",
  },
  ServerListIndicators: {
    group: "servers",
    en: "A round button under Home counts your friends who are online, or your servers. Point at it for the full text.",
    ru: "Круглая кнопка под «Домой» показывает, сколько друзей в сети или сколько у вас серверов. Полный текст появляется при наведении.",
    tr: "Ana Sayfa'nın altındaki yuvarlak düğme çevrimiçi arkadaşlarını veya sunucularını sayar. Tam metin için üzerine gel.",
  },
  TypingIndicator: {
    group: "servers",
    en: "A channel in the list where someone is typing shows moving dots, avatars or both. `/phoecord typing` says it in words. The open channel, muted channels, and people you ignore or blocked are left out until you switch them on.",
    ru: "Канал в списке, где кто-то печатает, отмечен точками, аватарами или и тем и другим. `/phoecord typing` говорит то же словами. Открытый канал, заглушённые каналы, игнорируемые и заблокированные люди не показываются, пока вы их не включите.",
    tr: "Listede birinin yazdığı kanal hareketli noktalar, avatarlar veya ikisiyle işaretlenir. `/phoecord typing` bunu yazıyla söyler. Açık kanal, sessize alınmış kanallar, yok saydığın ve engellediğin kişiler sen açana kadar gösterilmez.",
  },
  MutedServersActivityBadge: {
    group: "servers", on: "YYN",
    en: "A muted server keeps the small badge that says someone is in voice, streaming or in an activity. Its messages and mentions stay muted. There is nothing to set.",
    ru: "У заглушённого сервера остаётся значок, что кто-то в голосовом канале, ведёт трансляцию или запустил активность. Сообщения и упоминания по-прежнему заглушены. Настроек нет.",
    tr: "Sessize aldığın sunucuda, birinin seste, yayında veya etkinlikte olduğunu söyleyen küçük rozet kalır. Mesajları ve bahsetmeleri yine sessizdir. Ayarı yok.",
  },
  PlainFolderIcon: {
    group: "servers",
    en: "A closed server folder shows one folder picture in its own colour, not four tiny server icons. There is nothing to set.",
    ru: "Закрытая папка серверов показывает одну картинку папки своего цвета, а не четыре крошечных значка. Настроек нет.",
    tr: "Kapalı sunucu klasörü dört minik simge yerine kendi renginde tek bir klasör resmi gösterir. Ayarı yok.",
  },
  HorizontalServerList: {
    group: "servers", on: "YYN",
    en: "The servers stand in a row along the top or the bottom of the window, and the channel list gets the free width. The wheel scrolls the row, an open folder shows its servers beside it. Midnight has a look of its own for it.",
    ru: "Серверы стоят в ряд вдоль верха или низа окна, а освободившуюся ширину занимает список каналов. Колесо прокручивает ряд, открытая папка показывает свои серверы рядом. У темы Midnight для этого есть своё оформление.",
    tr: "Sunucular pencerenin üstünde veya altında yan yana durur, boşalan genişliği kanal listesi alır. Tekerlek sırayı kaydırır, açık klasör sunucularını yanında gösterir. Midnight temasının bunun için ayrı bir görünümü var.",
  },
  BetterFolders: {
    group: "servers", on: "YYN",
    en: "Open a folder and its servers stand in a column of their own beside the server list. Close it and the column is gone. The settings can close the other folders when you open one, close all of them on Home, or open a server's folder when you go to the server. Restart Discord after a change. With HorizontalServerList on, the row shows the servers itself and there is no column.",
    ru: "Откройте папку, и её серверы встанут в отдельную колонку рядом со списком серверов. Закройте, и колонка исчезнет. В настройках можно закрывать остальные папки при открытии одной, закрывать все на главной или открывать папку сервера при переходе на него. После изменений перезапустите Discord. Вместе с HorizontalServerList колонки нет: серверы показывает сам ряд.",
    tr: "Bir klasörü aç, sunucuları sunucu listesinin yanında ayrı bir sütunda dursun. Kapatınca sütun gider. Ayarlarla bir klasör açınca diğerlerini, ana sayfada hepsini kapatabilir veya geçtiğin sunucunun klasörünü açabilirsin. Değişiklikten sonra Discord'u yeniden başlat. HorizontalServerList açıkken sütun olmaz, sunucuları sıra kendisi gösterir.",
  },
  QuickSwitcherFilter: {
    group: "servers", on: "YYN",
    en: "In the quick switcher (Ctrl+K) servers, channels, DMs and friends come first, and people who are neither friends nor in a DM with you come last, or not at all. A search for `@name` and an empty search stay as they are.",
    ru: "В быстром переходе (Ctrl+K) сначала идут серверы, каналы, ЛС и друзья, а те, кто не друг и с кем нет ЛС, последними или не показываются совсем. Поиск `@имя` и пустой поиск не меняются.",
    tr: "Hızlı geçişte (Ctrl+K) önce sunucular, kanallar, DM'ler ve arkadaşlar gelir; arkadaşın olmayan ve DM'inde bulunmayan kişiler en sonda durur veya hiç görünmez. `@ad` araması ve boş arama değişmez.",
  },
  OverrideForumDefaults: {
    group: "servers",
    en: "Every forum channel opens in the layout and the order you choose, whatever its server set.",
    ru: "Каждый форум открывается в выбранном вами виде и порядке, что бы ни задал сервер.",
    tr: "Sunucu ne ayarlamış olursa olsun her forum kanalı senin seçtiğin düzen ve sırayla açılır.",
  },
  NewGuildSettings: {
    group: "servers",
    en: "A server you join gets your notification settings at once: muted, no @everyone, no role mentions and so on. `/phoecord newguildsettings` sets them for the server you are in.",
    ru: "Сервер, на который вы заходите, сразу получает ваши настройки уведомлений: без звука, без @everyone, без упоминаний ролей и так далее. `/phoecord newguildsettings` применяет их к текущему серверу.",
    tr: "Katıldığın sunucu bildirim ayarlarını hemen alır: sessiz, @everyone yok, rol bahsetmesi yok gibi. `/phoecord newguildsettings` bunları bulunduğun sunucuya uygular.",
  },
  PauseInvitesForever: {
    group: "servers",
    en: "**{:menu-pause-invites}** in a server's menu says whether invites are open and pauses them with no end date, until you open them again. In a command: `/phoecord pauseinvites`. You need the permission to manage the server.",
    ru: "**{:menu-pause-invites}** в меню сервера говорит, открыты ли приглашения, и приостанавливает их без срока, пока вы не вернёте. Командой: `/phoecord pauseinvites`. Нужно право управлять сервером.",
    tr: "Sunucu menüsündeki **{:menu-pause-invites}** davetlerin açık olup olmadığını söyler ve sen açana kadar süresiz duraklatır. Komutla: `/phoecord pauseinvites`. Sunucuyu yönetme iznin olmalı.",
  },
  PermissionFreeWill: {
    group: "servers",
    en: "**{:pfw-menu}** in a channel's menu opens PhoeCord's own editor of its permissions, without Discord's checks that stop you. Switch the two settings off and it warns you before a risky save. Discord's own editor is not changed.",
    ru: "**{:pfw-menu}** в меню канала открывает редактор прав PhoeCord, без проверок Discord, которые вас останавливают. Если выключить две настройки, перед рискованным сохранением будет предупреждение. Редактор самого Discord не меняется.",
    tr: "Kanal menüsündeki **{:pfw-menu}** PhoeCord'un kendi izin düzenleyicisini, Discord'un seni durduran denetimleri olmadan açar. İki ayarı kapatırsan riskli kayıttan önce uyarır. Discord'un kendi düzenleyicisi değişmez.",
  },
  NoOnboardingDelay: {
    group: "servers",
    en: "The two three-second waits on a server's welcome questions are gone. There is nothing to set.",
    ru: "Убирает два ожидания по три секунды в вопросах при входе на сервер. Настроек нет.",
    tr: "Sunucunun karşılama sorularındaki iki üç saniyelik bekleme kalkar. Ayarı yok.",
  },
  ShowHiddenChannels: {
    group: "servers",
    en: "The channels you cannot open stand in the list as **No Access** with a lock, and voice channels show who is in them. Opening one shows its kind, category and creation date. Discord no longer sends their names, so no mod can show them. A setting lists only voice and stage channels. Restart Discord after switching it on.",
    ru: "Каналы, которые вам не открыть, стоят в списке как **Нет доступа** с замком, а в голосовых видно, кто там сидит. Внутри написано, что это за канал, в какой он категории и когда создан. Их названий Discord больше не присылает, поэтому их не покажет ни один мод. Настройка оставляет только голосовые каналы и трибуны. После включения перезапустите Discord.",
    tr: "Açamadığın kanallar listede kilitle birlikte **Erişim Yok** olarak durur, ses kanallarında kimlerin olduğu görünür. Birini açınca türü, kategorisi ve oluşturulma tarihi yazar. Discord artık adlarını göndermediği için hiçbir mod gösteremez. Bir ayar yalnızca ses ve sahne kanallarını listeler. Açtıktan sonra Discord'u yeniden başlat.",
  },
  ShowHiddenThings: {
    group: "servers",
    en: "A ⏱ mark after people who are timed out in the member list, and a moderator section on profiles: when they joined, until when they are timed out, and more. `/phoecord hiddenthings` lists timeouts and paused invites of the server.",
    ru: "Пометка ⏱ у людей в тайм-ауте в списке участников и раздел модератора в профиле: когда человек пришёл, до какого времени тайм-аут и прочее. `/phoecord hiddenthings` перечисляет тайм-ауты и приостановленные приглашения сервера.",
    tr: "Üye listesinde susturulmuş kişilerin yanında ⏱ işareti ve profillerde bir moderatör bölümü: ne zaman katıldı, ne zamana kadar susturuldu ve daha fazlası. `/phoecord hiddenthings` sunucudaki susturmaları ve duraklatılmış davetleri listeler.",
  },
  AccountPanelServerProfile: {
    group: "servers", on: "YNN",
    en: "Right-click your name at the bottom left to open your profile for the open server; on Home it is your ordinary profile. A setting makes the left click do the same. It is not found on every Discord build.",
    ru: "Правый клик по вашему имени слева внизу открывает ваш профиль для открытого сервера, а на «Домой» обычный. Настройка делает то же для левого клика. Есть не на каждой сборке Discord.",
    tr: "Sol alttaki adına sağ tıklamak açık sunucudaki profilini açar; Ana Sayfa'da normal profilindir. Bir ayar sol tıklamayı da öyle yapar. Her Discord derlemesinde bulunmaz.",
  },
  FriendInvites: {
    group: "servers",
    en: "`/phoecord create-friend-invite` makes a link that adds whoever opens it as your friend, `view-friend-invites` lists your links and `revoke-friend-invites` cancels them.",
    ru: "`/phoecord create-friend-invite` создаёт ссылку, по которой вас добавляют в друзья, `view-friend-invites` показывает ваши ссылки, `revoke-friend-invites` отменяет их.",
    tr: "`/phoecord create-friend-invite` açanı arkadaş olarak ekleyen bir bağlantı yapar, `view-friend-invites` bağlantılarını listeler, `revoke-friend-invites` iptal eder.",
  },
};
