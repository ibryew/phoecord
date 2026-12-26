import type { Help } from "./types.ts";

export const NOTIFICATIONS: Record<string, Help> = {
  NotificationVolume: {
    group: "notifications", on: "YYN",
    en: "Three volumes, for message sounds, for call tones and for the rest (joining, muting, streams), each from 0 to 100 percent of Discord's own. It can make them quieter, not louder. Voices, videos and the soundboard are not touched.",
    ru: "Три громкости: для звуков сообщений, для звонков и для остального (вход, отключение микрофона, трансляции), каждая от 0 до 100 процентов от громкости Discord. Сделать можно только тише. Голоса, видео и звуковая панель не меняются.",
    tr: "Üç ses düzeyi: mesaj sesleri, arama sesleri ve kalanlar (katılma, susturma, yayın); her biri Discord'unkinin yüzde 0 ile 100'ü arası. Yalnızca kısabilir, yükseltemez. Konuşmalara, videolara ve ses paneline dokunmaz.",
  },
  CustomSounds: {
    group: "notifications", on: "YNN",
    en: "Pick your own MP3, WAV or Ogg file, up to 30 seconds and 10 MB, for each of 19 Discord sounds: messages, mentions, calls, joining, muting and more. A play button lets you hear it, and a reset brings Discord's sound back. Your sounds play on the system's default output. For volume use NotificationVolume.",
    ru: "Для каждого из 19 звуков Discord можно выбрать свой файл MP3, WAV или Ogg, до 30 секунд и 10 МБ: сообщения, упоминания, звонки, вход, отключение микрофона и другие. Звук можно прослушать, а сброс возвращает звук Discord. Свои звуки играют на устройстве вывода по умолчанию. Громкость задаёт NotificationVolume.",
    tr: "Discord'un 19 sesinin her biri için kendi MP3, WAV veya Ogg dosyanı seç, en çok 30 saniye ve 10 MB: mesajlar, bahsetmeler, aramalar, katılma, susturma ve diğerleri. Dinleyebilir, sıfırlayıp Discord'un sesine dönebilirsin. Kendi seslerin sistemin varsayılan çıkışında çalar. Ses düzeyi için NotificationVolume'u kullan.",
  },
  SecretRingToneEnabler: {
    group: "notifications", on: "YYN",
    en: "Incoming calls ring with one of Discord's two rare tones, or always with the second one. The tone you hear when you call stays.",
    ru: "Входящие звонки звучат одной из двух редких мелодий Discord или всегда второй из них. Гудок при вашем звонке не меняется.",
    tr: "Gelen aramalar Discord'un iki nadir zil sesinden biriyle, istersen hep ikincisiyle çalar. Sen ararken duyduğun ses değişmez.",
  },
  KeywordNotify: {
    group: "notifications",
    en: "Write words, one per line, or patterns as `/regex/flags`. When a message has one, you get a notification. The setting **which servers** picks your listed servers or all of them. `/phoecord keywords` shows the last 50 finds. Only messages your client receives while PhoeCord runs are checked.",
    ru: "Впишите слова, по одному на строку, или шаблоны вида `/regex/flags`. Когда слово встречается в сообщении, приходит уведомление. В настройках выбирается, следить за перечисленными серверами или за всеми. `/phoecord keywords` показывает последние 50 находок. Проверяются только сообщения, которые клиент получает, пока работает PhoeCord.",
    tr: "Her satıra bir kelime veya `/regex/flags` biçiminde kalıp yaz. Bir mesajda geçince bildirim alırsın. Yalnızca yazdığın sunucuların mı yoksa hepsinin mi izleneceğini ayarlardan seçersin. `/phoecord keywords` son 50 eşleşmeyi gösterir. Yalnızca PhoeCord çalışırken istemcine gelen mesajlar denetlenir.",
  },
  OnePingPerDM: {
    group: "notifications",
    en: "The first new message in a DM pings; the next ones stay quiet until you read it. The settings choose DMs, groups or both, and can let mentions through.",
    ru: "Первое новое сообщение в ЛС приходит со звуком, следующие молчат, пока вы не прочитаете. В настройках выбираются ЛС, группы или всё вместе, и можно пропускать упоминания.",
    tr: "DM'deki ilk yeni mesaj bildirim verir, sonrakiler sen okuyana kadar sessiz kalır. Ayarlardan DM'leri, grupları veya ikisini seçebilir, bahsetmelerin geçmesine izin verebilirsin.",
  },
  ActiveAccountNotifications: {
    group: "notifications",
    en: "With several accounts signed in, only the one on the screen shows notifications for messages. The others keep their unread marks. The settings can let their DMs and mentions through, or name accounts that always notify. Calls and friend requests are not changed.",
    ru: "Если аккаунтов несколько, уведомления о сообщениях показывает только тот, что на экране. У остальных остаются отметки непрочитанного. В настройках можно пропускать их ЛС и упоминания или назвать аккаунты, которые уведомляют всегда. Звонки и заявки в друзья не меняются.",
    tr: "Birden çok hesap açıksa mesaj bildirimlerini yalnızca ekrandaki hesap gösterir. Diğerlerinin okunmamış işaretleri kalır. Ayarlarla onların DM'lerine ve bahsetmelerine izin verebilir veya her zaman bildirecek hesapları yazabilirsin. Aramalar ve arkadaşlık istekleri değişmez.",
  },
  RelationshipNotifier: {
    group: "notifications",
    en: "A notification says when someone removes you as a friend or takes back a request, and when you are removed from a server or a group. Each kind has a switch.",
    ru: "Уведомление сообщает, что кто-то удалил вас из друзей или отозвал заявку, и что вас убрали с сервера или из группы. У каждого вида свой переключатель.",
    tr: "Biri seni arkadaşlıktan çıkarınca veya isteğini geri çekince, bir sunucudan ya da gruptan çıkarılınca bildirim gelir. Her türün kendi anahtarı var.",
  },
  ReadReceipts: {
    group: "notifications",
    en: "Under your last message in a DM stands \"Sent\", then \"Seen\" once the other person does something there. It is a guess from their activity: Discord does not tell anyone what was read. In a group you see the avatars of those who did something, or their number. Not on servers.",
    ru: "Под вашим последним сообщением в ЛС стоит «Отправлено», а потом «Просмотрено», когда собеседник что-то там сделает. Это догадка по его активности: Discord никому не сообщает, что прочитано. В группе видны аватары тех, кто что-то сделал, или их число. На серверах этого нет.",
    tr: "DM'deki son mesajının altında \"Gönderildi\", karşıdaki orada bir şey yapınca \"Görüldü\" yazar. Bu, etkinliğine bakan bir tahmindir: Discord neyin okunduğunu kimseye söylemez. Grupta bir şey yapanların avatarları veya sayısı görünür. Sunucularda yoktur.",
  },
  NoPendingCount: {
    group: "notifications",
    en: "The number of incoming friend requests is not shown. The requests themselves are still on the Friends page.",
    ru: "Число входящих заявок в друзья не показывается. Сами заявки остаются на странице друзей.",
    tr: "Gelen arkadaşlık isteklerinin sayısı gösterilmez. İstekler Arkadaşlar sayfasında durur.",
  },
  NoSystemBadge: {
    group: "notifications", on: "YNN",
    en: "The number of unread messages is gone from the taskbar button, and the tray icon stays plain. There is nothing to set.",
    ru: "С кнопки на панели задач пропадает число непрочитанных, а значок в трее остаётся обычным. Настроек нет.",
    tr: "Görev çubuğu düğmesindeki okunmamış sayısı kalkar, tepsi simgesi sade kalır. Ayarı yok.",
  },
};
