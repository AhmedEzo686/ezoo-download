#!/usr/bin/env python3
"""The app's texts in its 8 languages (the same as the Windows program's):
writes app/src/main/java/com/ezoo/download/Strings.kt and the few texts
Android itself shows (res/values*/strings.xml).

    python3 android/tools/strings.py
"""
import os

LANGS = ["en", "ar", "fr", "es", "de", "pt", "tr", "ru"]

# key: en, ar, fr, es, de, pt, tr, ru      ({0}, {1}: what goes in)
T = {
"not_link": ["This is not a download link", "هذا ليس رابط تحميل", "Ce n'est pas un lien de téléchargement", "Esto no es un enlace de descarga", "Das ist kein Download-Link", "Isto não é um link de download", "Bu bir indirme bağlantısı değil", "Это не ссылка для загрузки"],
"no_qualities_media": ["No qualities were found for this video, but the page has files below", "لم يُعثر على جودات لهذا الفيديو، لكن في الصفحة ملفات بالأسفل", "Aucune qualité trouvée pour cette vidéo, mais la page contient des fichiers ci-dessous", "No se encontraron calidades para este vídeo, pero la página tiene archivos abajo", "Für dieses Video wurden keine Qualitäten gefunden, aber die Seite hat Dateien unten", "Nenhuma qualidade encontrada para este vídeo, mas a página tem arquivos abaixo", "Bu video için kalite bulunamadı, ancak sayfada aşağıda dosyalar var", "Качества для этого видео не найдены, но на странице есть файлы ниже"],
"no_video": ["No video was found at this link: {0}", "لم يُعثر على فيديو في هذا الرابط: {0}", "Aucune vidéo trouvée à ce lien : {0}", "No se encontró ningún vídeo en este enlace: {0}", "Unter diesem Link wurde kein Video gefunden: {0}", "Nenhum vídeo encontrado neste link: {0}", "Bu bağlantıda video bulunamadı: {0}", "По этой ссылке видео не найдено: {0}"],
"in_list": ["This link is already in the list", "هذا الرابط موجود في القائمة بالفعل", "Ce lien est déjà dans la liste", "Este enlace ya está en la lista", "Dieser Link ist bereits in der Liste", "Este link já está na lista", "Bu bağlantı zaten listede", "Эта ссылка уже есть в списке"],
"cant_add": ["Could not add the download", "تعذّرت إضافة التحميل", "Impossible d'ajouter le téléchargement", "No se pudo añadir la descarga", "Der Download konnte nicht hinzugefügt werden", "Não foi possível adicionar o download", "İndirme eklenemedi", "Не удалось добавить загрузку"],
"started": ["Download started", "بدأ التحميل", "Téléchargement lancé", "Descarga iniciada", "Download gestartet", "Download iniciado", "İndirme başladı", "Загрузка началась"],
"added_later": ["Added to the list", "أُضيف إلى القائمة", "Ajouté à la liste", "Añadido a la lista", "Zur Liste hinzugefügt", "Adicionado à lista", "Listeye eklendi", "Добавлено в список"],
"dl_details": ["Download details", "تفاصيل التحميل", "Détails du téléchargement", "Detalles de la descarga", "Download-Details", "Detalhes do download", "İndirme ayrıntıları", "Сведения о загрузке"],
"new_dl": ["New download", "تحميل جديد", "Nouveau téléchargement", "Nueva descarga", "Neuer Download", "Novo download", "Yeni indirme", "Новая загрузка"],
"link_clip": ["Link (taken from the clipboard)", "الرابط (مأخوذ من الحافظة)", "Lien (pris dans le presse-papiers)", "Enlace (tomado del portapapeles)", "Link (aus der Zwischenablage)", "Link (da área de transferência)", "Bağlantı (panodan alındı)", "Ссылка (из буфера обмена)"],
"link": ["Link", "الرابط", "Lien", "Enlace", "Link", "Link", "Bağlantı", "Ссылка"],
"paste": ["Paste", "لصق", "Coller", "Pegar", "Einfügen", "Colar", "Yapıştır", "Вставить"],
"checking": ["Checking the link…", "جارٍ فحص الرابط…", "Vérification du lien…", "Comprobando el enlace…", "Link wird geprüft…", "Verificando o link…", "Bağlantı denetleniyor…", "Проверка ссылки…"],
"looking_video": ["Looking for the video and its qualities…", "جارٍ البحث عن الفيديو وجوداته…", "Recherche de la vidéo et de ses qualités…", "Buscando el vídeo y sus calidades…", "Video und Qualitäten werden gesucht…", "Procurando o vídeo e suas qualidades…", "Video ve kaliteleri aranıyor…", "Поиск видео и его качества…"],
"file_name": ["File name", "اسم الملف", "Nom du fichier", "Nombre del archivo", "Dateiname", "Nome do arquivo", "Dosya adı", "Имя файла"],
"from_server": ["From the server", "من الخادم", "Du serveur", "Del servidor", "Vom Server", "Do servidor", "Sunucudan", "С сервера"],
"size": ["Size", "الحجم", "Taille", "Tamaño", "Größe", "Tamanho", "Boyut", "Размер"],
"unknown": ["Unknown", "غير معروف", "Inconnue", "Desconocido", "Unbekannt", "Desconhecido", "Bilinmiyor", "Неизвестно"],
"connections": ["Connections", "الاتصالات", "Connexions", "Conexiones", "Verbindungen", "Conexões", "Bağlantılar", "Соединения"],
"save_to_tap": ["Save to (tap to change)", "مكان الحفظ (اضغط لتغييره)", "Enregistrer dans (touchez pour changer)", "Guardar en (toca para cambiar)", "Speichern in (zum Ändern tippen)", "Salvar em (toque para mudar)", "Kayıt yeri (değiştirmek için dokunun)", "Сохранить в (нажмите, чтобы изменить)"],
"other_files": ["Other files on the page", "ملفات أخرى في الصفحة", "Autres fichiers de la page", "Otros archivos de la página", "Weitere Dateien der Seite", "Outros arquivos da página", "Sayfadaki diğer dosyalar", "Другие файлы на странице"],
"stream": ["Stream", "بث", "Flux", "Stream", "Stream", "Stream", "Yayın", "Поток"],
"start_dl": ["⬇ Start download", "⬇ ابدأ التحميل", "⬇ Télécharger", "⬇ Iniciar descarga", "⬇ Download starten", "⬇ Iniciar download", "⬇ İndirmeyi başlat", "⬇ Начать загрузку"],
"later": ["Later", "لاحقًا", "Plus tard", "Más tarde", "Später", "Depois", "Sonra", "Позже"],
"change": ["Change", "تغيير", "Changer", "Cambiar", "Ändern", "Mudar", "Değiştir", "Изменить"],
"video": ["Video", "فيديو", "Vidéo", "Vídeo", "Video", "Vídeo", "Video", "Видео"],
"found_video": ["Video found · choose a quality", "عُثر على فيديو · اختر الجودة", "Vidéo trouvée · choisissez une qualité", "Vídeo encontrado · elige una calidad", "Video gefunden · Qualität wählen", "Vídeo encontrado · escolha uma qualidade", "Video bulundu · bir kalite seçin", "Видео найдено · выберите качество"],
"audio_only": ["Audio only", "صوت فقط", "Audio seul", "Solo audio", "Nur Audio", "Somente áudio", "Yalnızca ses", "Только звук"],
"blocked_page_title": ["This page is an ad and was blocked", "هذه الصفحة إعلان وقد حُجبت", "Cette page est une publicité et a été bloquée", "Esta página es un anuncio y fue bloqueada", "Diese Seite ist Werbung und wurde blockiert", "Esta página é um anúncio e foi bloqueada", "Bu sayfa bir reklam ve engellendi", "Эта страница — реклама, и она заблокирована"],
"blocked_page_text": ["Ezoo Download blocked this page because it is on the ad lists.", "حجب Ezoo Download هذه الصفحة لأنها مدرجة في قوائم الإعلانات.", "Ezoo Download a bloqué cette page car elle figure dans les listes de publicités.", "Ezoo Download bloqueó esta página porque está en las listas de anuncios.", "Ezoo Download hat diese Seite blockiert, weil sie auf den Werbelisten steht.", "O Ezoo Download bloqueou esta página porque ela está nas listas de anúncios.", "Ezoo Download bu sayfayı reklam listelerinde olduğu için engelledi.", "Ezoo Download заблокировал эту страницу, так как она есть в списках рекламы."],
"redirect_blocked": ["Blocked a redirect to another site: {0}", "حُجب تحويل إلى موقع آخر: {0}", "Redirection vers un autre site bloquée : {0}", "Se bloqueó una redirección a otro sitio: {0}", "Weiterleitung auf eine andere Seite blockiert: {0}", "Redirecionamento para outro site bloqueado: {0}", "Başka bir siteye yönlendirme engellendi: {0}", "Заблокировано перенаправление на другой сайт: {0}"],
"popup_blocked": ["Blocked a pop-up window", "حُجبت نافذة منبثقة", "Fenêtre pop-up bloquée", "Se bloqueó una ventana emergente", "Pop-up-Fenster blockiert", "Janela pop-up bloqueada", "Açılır pencere engellendi", "Всплывающее окно заблокировано"],
"blob_dl": ["This file is made inside the page itself and can't be downloaded from outside it", "يُنشأ هذا الملف داخل الصفحة نفسها ولا يمكن تحميله من خارجها", "Ce fichier est créé dans la page elle-même et ne peut pas être téléchargé hors de celle-ci", "Este archivo se crea dentro de la propia página y no se puede descargar fuera de ella", "Diese Datei entsteht in der Seite selbst und kann nicht außerhalb davon geladen werden", "Este arquivo é criado dentro da própria página e não pode ser baixado fora dela", "Bu dosya sayfanın içinde oluşturuluyor ve dışarıdan indirilemez", "Этот файл создаётся внутри самой страницы и не может быть загружен вне её"],
"lists_preparing": ["The protection lists are still being prepared…", "ما زالت قوائم الحماية قيد التجهيز…", "Les listes de protection sont en préparation…", "Las listas de protección aún se están preparando…", "Die Schutzlisten werden noch vorbereitet…", "As listas de proteção ainda estão sendo preparadas…", "Koruma listeleri hâlâ hazırlanıyor…", "Списки защиты ещё готовятся…"],
"adblock_on": ["Ad blocking is on", "حجب الإعلانات مفعّل", "Le blocage des publicités est activé", "El bloqueo de anuncios está activado", "Werbeblocker ist an", "O bloqueio de anúncios está ativado", "Reklam engelleme açık", "Блокировка рекламы включена"],
"adblock_off_site": ["Ad blocking is off on {0}", "حجب الإعلانات متوقف في {0}", "Le blocage des publicités est désactivé sur {0}", "El bloqueo de anuncios está desactivado en {0}", "Werbeblocker ist auf {0} aus", "O bloqueio de anúncios está desativado em {0}", "{0} için reklam engelleme kapalı", "Блокировка рекламы отключена на {0}"],
"blocked_here": ["Blocked {0} ads and trackers on this page", "حُجب {0} من الإعلانات والمتتبعات في هذه الصفحة", "{0} publicités et traqueurs bloqués sur cette page", "{0} anuncios y rastreadores bloqueados en esta página", "{0} Werbungen und Tracker auf dieser Seite blockiert", "{0} anúncios e rastreadores bloqueados nesta página", "Bu sayfada {0} reklam ve izleyici engellendi", "На этой странице заблокировано рекламы и трекеров: {0}"],
"site_on": ["Turn ad blocking on for this site", "تفعيل حجب الإعلانات في هذا الموقع", "Activer le blocage sur ce site", "Activar el bloqueo en este sitio", "Werbeblocker für diese Seite einschalten", "Ativar o bloqueio neste site", "Bu sitede reklam engellemeyi aç", "Включить блокировку на этом сайте"],
"site_off": ["Turn ad blocking off for this site", "إيقاف حجب الإعلانات في هذا الموقع", "Désactiver le blocage sur ce site", "Desactivar el bloqueo en este sitio", "Werbeblocker für diese Seite ausschalten", "Desativar o bloqueio neste site", "Bu sitede reklam engellemeyi kapat", "Отключить блокировку на этом сайте"],
"adblock_settings": ["Ad blocking settings", "إعدادات حجب الإعلانات", "Réglages du blocage des publicités", "Ajustes del bloqueo de anuncios", "Werbeblocker-Einstellungen", "Configurações do bloqueio de anúncios", "Reklam engelleme ayarları", "Настройки блокировки рекламы"],
"search_hint": ["Search or type a web address", "ابحث أو اكتب عنوان موقع", "Rechercher ou saisir une adresse", "Busca o escribe una dirección web", "Suchen oder Adresse eingeben", "Pesquise ou digite um endereço", "Arayın veya bir adres yazın", "Поиск или адрес сайта"],
"back": ["Back", "رجوع", "Retour", "Atrás", "Zurück", "Voltar", "Geri", "Назад"],
"forward": ["Forward", "تقدّم", "Avancer", "Adelante", "Vorwärts", "Avançar", "İleri", "Вперёд"],
"reload": ["Reload page", "إعادة تحميل الصفحة", "Recharger la page", "Recargar la página", "Seite neu laden", "Recarregar página", "Sayfayı yenile", "Обновить страницу"],
"copy_link": ["Copy link", "نسخ الرابط", "Copier le lien", "Copiar enlace", "Link kopieren", "Copiar link", "Bağlantıyı kopyala", "Копировать ссылку"],
"copied": ["Copied", "تم النسخ", "Copié", "Copiado", "Kopiert", "Copiado", "Kopyalandı", "Скопировано"],
"dl_from_page": ["Download from this page", "التحميل من هذه الصفحة", "Télécharger depuis cette page", "Descargar de esta página", "Von dieser Seite herunterladen", "Baixar desta página", "Bu sayfadan indir", "Скачать с этой страницы"],
"open_other": ["Open in another browser", "فتح في متصفح آخر", "Ouvrir dans un autre navigateur", "Abrir en otro navegador", "In anderem Browser öffnen", "Abrir em outro navegador", "Başka tarayıcıda aç", "Открыть в другом браузере"],
"dl_video": ["⬇ Download video", "⬇ تحميل الفيديو", "⬇ Télécharger la vidéo", "⬇ Descargar vídeo", "⬇ Video herunterladen", "⬇ Baixar vídeo", "⬇ Videoyu indir", "⬇ Скачать видео"],
"file_on_page": ["⬇ 1 file on the page", "⬇ ملف واحد في الصفحة", "⬇ 1 fichier sur la page", "⬇ 1 archivo en la página", "⬇ 1 Datei auf der Seite", "⬇ 1 arquivo na página", "⬇ Sayfada 1 dosya", "⬇ 1 файл на странице"],
"files_on_page": ["⬇ {0} files on the page", "⬇ {0} ملفات في الصفحة", "⬇ {0} fichiers sur la page", "⬇ {0} archivos en la página", "⬇ {0} Dateien auf der Seite", "⬇ {0} arquivos na página", "⬇ Sayfada {0} dosya", "⬇ Файлов на странице: {0}"],
"open": ["Open", "فتح", "Ouvrir", "Abrir", "Öffnen", "Abrir", "Aç", "Открыть"],
"ezoo_browser": ["Ezoo Browser", "متصفح Ezoo", "Navigateur Ezoo", "Navegador Ezoo", "Ezoo-Browser", "Navegador Ezoo", "Ezoo Tarayıcı", "Браузер Ezoo"],
"browser_tagline": ["No ads, pop-ups or tracking · and any file or video can be downloaded", "بلا إعلانات ولا نوافذ منبثقة ولا تتبّع · ويمكنك تحميل أي ملف أو فيديو", "Sans publicités, pop-ups ni pistage · et tout fichier ou vidéo se télécharge", "Sin anuncios, ventanas emergentes ni rastreo · y puedes descargar cualquier archivo o vídeo", "Ohne Werbung, Pop-ups und Tracking · und jede Datei und jedes Video lässt sich laden", "Sem anúncios, pop-ups ou rastreamento · e qualquer arquivo ou vídeo pode ser baixado", "Reklam, açılır pencere ve izleme yok · her dosya ve video indirilebilir", "Без рекламы, всплывающих окон и слежки · и любой файл или видео можно скачать"],
"go": ["Go", "انتقال", "Aller", "Ir", "Los", "Ir", "Git", "Перейти"],
"stat_ads": ["ads and trackers blocked", "إعلانًا ومتتبعًا محجوبًا", "publicités et traqueurs bloqués", "anuncios y rastreadores bloqueados", "Werbungen und Tracker blockiert", "anúncios e rastreadores bloqueados", "engellenen reklam ve izleyici", "заблокировано рекламы и трекеров"],
"stat_popups": ["pop-ups and redirects blocked", "نافذة منبثقة وتحويلًا محجوبًا", "pop-ups et redirections bloqués", "ventanas emergentes y redirecciones bloqueadas", "Pop-ups und Weiterleitungen blockiert", "pop-ups e redirecionamentos bloqueados", "engellenen açılır pencere ve yönlendirme", "заблокировано окон и перенаправлений"],
"allowed_sites": ["Allowed sites", "المواقع المسموح بها", "Sites autorisés", "Sitios permitidos", "Erlaubte Seiten", "Sites permitidos", "İzin verilen siteler", "Разрешённые сайты"],
"adblock": ["Ad blocking", "حجب الإعلانات", "Blocage des publicités", "Bloqueo de anuncios", "Werbeblocker", "Bloqueio de anúncios", "Reklam engelleme", "Блокировка рекламы"],
"no_allowed": ["No allowed sites.\nIn the browser: tap 🛡 and choose \"Turn ad blocking off for this site\".", "لا توجد مواقع مسموح بها.\nمن المتصفح: اضغط 🛡 واختر \"إيقاف حجب الإعلانات في هذا الموقع\".", "Aucun site autorisé.\nDans le navigateur : touchez 🛡 et choisissez « Désactiver le blocage sur ce site ».", "No hay sitios permitidos.\nEn el navegador: toca 🛡 y elige «Desactivar el bloqueo en este sitio».", "Keine erlaubten Seiten.\nIm Browser: auf 🛡 tippen und „Werbeblocker für diese Seite ausschalten“ wählen.", "Nenhum site permitido.\nNo navegador: toque em 🛡 e escolha \"Desativar o bloqueio neste site\".", "İzin verilen site yok.\nTarayıcıda 🛡 simgesine dokunup \"Bu sitede reklam engellemeyi kapat\"ı seçin.", "Нет разрешённых сайтов.\nВ браузере нажмите 🛡 и выберите «Отключить блокировку на этом сайте»."],
"remove_short": ["Remove", "إزالة", "Retirer", "Quitar", "Entfernen", "Remover", "Kaldır", "Убрать"],
"stat_ads_short": ["ads blocked", "إعلانًا محجوبًا", "publicités bloquées", "anuncios bloqueados", "Werbungen blockiert", "anúncios bloqueados", "engellenen reklam", "заблокировано рекламы"],
"stat_popups_short": ["pop-ups blocked", "نافذة منبثقة محجوبة", "pop-ups bloqués", "ventanas emergentes bloqueadas", "Pop-ups blockiert", "pop-ups bloqueados", "engellenen açılır pencere", "заблокировано окон"],
"t_ads": ["Block ads", "حجب الإعلانات", "Bloquer les publicités", "Bloquear anuncios", "Werbung blockieren", "Bloquear anúncios", "Reklamları engelle", "Блокировать рекламу"],
"t_ads_sub": ["Open lists that update themselves", "قوائم مفتوحة تتحدّث تلقائيًا", "Listes ouvertes mises à jour automatiquement", "Listas abiertas que se actualizan solas", "Offene Listen, die sich selbst aktualisieren", "Listas abertas que se atualizam sozinhas", "Kendini güncelleyen açık listeler", "Открытые списки, обновляются сами"],
"t_popups": ["Block pop-ups", "حجب النوافذ المنبثقة", "Bloquer les pop-ups", "Bloquear ventanas emergentes", "Pop-ups blockieren", "Bloquear pop-ups", "Açılır pencereleri engelle", "Блокировать всплывающие окна"],
"t_popups_sub": ["and pages taking you to other sites on their own", "والتحويل التلقائي إلى مواقع أخرى", "et les redirections automatiques vers d'autres sites", "y las redirecciones automáticas a otros sitios", "und automatische Weiterleitungen auf andere Seiten", "e os redirecionamentos automáticos para outros sites", "ve diğer sitelere kendiliğinden yönlendirmeleri", "и автоматические переходы на другие сайты"],
"t_trackers": ["Block tracking", "حجب التتبّع", "Bloquer le pistage", "Bloquear el rastreo", "Tracking blockieren", "Bloquear rastreamento", "İzlemeyi engelle", "Блокировать слежку"],
"t_trackers_sub": ["Visit counters and tracking files", "عدّادات الزيارات وملفات التتبّع", "Compteurs de visites et fichiers de pistage", "Contadores de visitas y archivos de rastreo", "Besucherzähler und Tracking-Dateien", "Contadores de visitas e arquivos de rastreamento", "Ziyaret sayaçları ve izleme dosyaları", "Счётчики посещений и файлы слежки"],
"t_cookies": ["Hide cookie notices", "إخفاء طلبات ملفات تعريف الارتباط", "Masquer les bandeaux de cookies", "Ocultar avisos de cookies", "Cookie-Hinweise ausblenden", "Ocultar avisos de cookies", "Çerez bildirimlerini gizle", "Скрывать уведомления о cookie"],
"t_cookies_sub": ["Messages that cover the page", "الرسائل التي تغطي الصفحة", "Messages qui recouvrent la page", "Mensajes que tapan la página", "Meldungen, die die Seite verdecken", "Mensagens que cobrem a página", "Sayfayı kaplayan mesajlar", "Сообщения, закрывающие страницу"],
"t_annoy": ["Hide annoyances", "إخفاء العناصر المزعجة", "Masquer les nuisances", "Ocultar molestias", "Störendes ausblenden", "Ocultar incômodos", "Rahatsız edici öğeleri gizle", "Скрывать раздражающее"],
"t_annoy_sub": ["Notification and app banners over the page", "لافتات الإشعارات والتطبيقات فوق الصفحة", "Bandeaux de notifications et d'applis sur la page", "Banners de notificaciones y apps sobre la página", "Benachrichtigungs- und App-Banner über der Seite", "Banners de notificações e apps sobre a página", "Sayfanın üstündeki bildirim ve uygulama afişleri", "Баннеры уведомлений и приложений поверх страницы"],
"allowed_sub": ["Sites where you don't want ads blocked", "مواقع لا تريد حجب الإعلانات فيها", "Sites où vous ne voulez pas bloquer les publicités", "Sitios donde no quieres bloquear anuncios", "Seiten, auf denen keine Werbung blockiert werden soll", "Sites onde você não quer bloquear anúncios", "Reklamların engellenmesini istemediğiniz siteler", "Сайты, где реклама не блокируется"],
"lists": ["Lists", "القوائم", "Listes", "Listas", "Listen", "Listas", "Listeler", "Списки"],
"never_loaded": ["Not downloaded yet", "لم تُحمَّل بعد", "Pas encore téléchargées", "Aún no descargadas", "Noch nicht geladen", "Ainda não baixadas", "Henüz indirilmedi", "Ещё не загружены"],
"last_update": ["Last update: {0}", "آخر تحديث: {0}", "Dernière mise à jour : {0}", "Última actualización: {0}", "Letzte Aktualisierung: {0}", "Última atualização: {0}", "Son güncelleme: {0}", "Обновлено: {0}"],
"update": ["Update", "تحديث", "Mettre à jour", "Actualizar", "Aktualisieren", "Atualizar", "Güncelle", "Обновить"],
"lists_note": ["The protection lists are well-known open lists (including one for Arabic sites), downloaded from their sources and updated automatically every few days.", "قوائم الحماية قوائم مفتوحة معروفة (منها قائمة للمواقع العربية)، تُحمَّل من مصادرها وتُحدَّث تلقائيًا كل بضعة أيام.", "Les listes de protection sont des listes ouvertes connues, téléchargées depuis leurs sources et mises à jour automatiquement tous les quelques jours.", "Las listas de protección son listas abiertas conocidas, descargadas de sus fuentes y actualizadas automáticamente cada pocos días.", "Die Schutzlisten sind bekannte offene Listen, die von ihren Quellen geladen und alle paar Tage automatisch aktualisiert werden.", "As listas de proteção são listas abertas conhecidas, baixadas de suas fontes e atualizadas automaticamente a cada poucos dias.", "Koruma listeleri bilinen açık listelerdir; kaynaklarından indirilir ve birkaç günde bir kendiliğinden güncellenir.", "Списки защиты — известные открытые списки, загружаются из своих источников и обновляются сами раз в несколько дней."],
"pause_all": ["Pause all", "إيقاف الكل", "Tout suspendre", "Pausar todo", "Alle anhalten", "Pausar tudo", "Tümünü duraklat", "Приостановить все"],
"resume_all": ["Resume all", "استئناف الكل", "Tout reprendre", "Reanudar todo", "Alle fortsetzen", "Retomar tudo", "Tümünü sürdür", "Возобновить все"],
"n_running": ["{0} downloads running", "{0} تحميلات جارية", "{0} téléchargements en cours", "{0} descargas en curso", "{0} Downloads laufen", "{0} downloads em andamento", "{0} indirme sürüyor", "Идёт загрузок: {0}"],
"n_done": ["✓ Download finished", "✓ اكتمل التحميل", "✓ Téléchargement terminé", "✓ Descarga completada", "✓ Download abgeschlossen", "✓ Download concluído", "✓ İndirme tamamlandı", "✓ Загрузка завершена"],
"n_failed": ["Download failed", "فشل التحميل", "Échec du téléchargement", "La descarga falló", "Download fehlgeschlagen", "O download falhou", "İndirme başarısız", "Ошибка загрузки"],
"folder_bad": ["This folder can't be used; choose one on the phone's storage or its card", "لا يمكن استخدام هذا المجلد، اختر مجلدًا من ذاكرة الهاتف أو بطاقته", "Ce dossier ne peut pas être utilisé ; choisissez-en un dans la mémoire du téléphone ou sa carte", "Esta carpeta no se puede usar; elige una de la memoria del teléfono o su tarjeta", "Dieser Ordner geht nicht; wähle einen im Telefonspeicher oder auf der Karte", "Esta pasta não pode ser usada; escolha uma na memória do celular ou no cartão", "Bu klasör kullanılamaz; telefon belleğinden veya kartından birini seçin", "Эту папку нельзя использовать; выберите папку в памяти телефона или на карте"],
"folder_access": ["Allow Ezoo Download access to all files, then choose the folder again", "اسمح لـ Ezoo Download بالوصول إلى جميع الملفات، ثم اختر المجلد مرة أخرى", "Autorisez Ezoo Download à accéder à tous les fichiers, puis choisissez à nouveau le dossier", "Permite a Ezoo Download acceder a todos los archivos y vuelve a elegir la carpeta", "Erlaube Ezoo Download den Zugriff auf alle Dateien und wähle den Ordner erneut", "Permita que o Ezoo Download acesse todos os arquivos e escolha a pasta de novo", "Ezoo Download'a tüm dosyalara erişim izni verin, sonra klasörü yeniden seçin", "Разрешите Ezoo Download доступ ко всем файлам и выберите папку снова"],
"folder_cant_write": ["The app can't write to this folder", "لا يستطيع التطبيق الكتابة في هذا المجلد", "L'application ne peut pas écrire dans ce dossier", "La app no puede escribir en esta carpeta", "Die App kann nicht in diesen Ordner schreiben", "O app não consegue gravar nesta pasta", "Uygulama bu klasöre yazamıyor", "Приложение не может писать в эту папку"],
"storage_main": ["Storage", "الذاكرة", "Mémoire", "Memoria", "Speicher", "Memória", "Bellek", "Память"],
"storage_card": ["Card", "البطاقة", "Carte", "Tarjeta", "Karte", "Cartão", "Kart", "Карта"],
"units": ["B KB MB GB TB", "بايت ك.ب م.ب ج.ب ت.ب", "o Ko Mo Go To", "B KB MB GB TB", "B KB MB GB TB", "B KB MB GB TB", "B KB MB GB TB", "Б КБ МБ ГБ ТБ"],
"of": ["{0} of {1}", "{0} من {1}", "{0} sur {1}", "{0} de {1}", "{0} von {1}", "{0} de {1}", "{0} / {1}", "{0} из {1}"],
"per_sec": ["{0}/s", "{0}/ث", "{0}/s", "{0}/s", "{0}/s", "{0}/s", "{0}/sn", "{0}/с"],
"left": ["{0} left", "متبقٍ {0}", "reste {0}", "faltan {0}", "noch {0}", "faltam {0}", "{0} kaldı", "осталось {0}"],
"storage_needed": ["Allow storage so files can be saved in Download/Ezoo", "اسمح بالوصول إلى التخزين لحفظ الملفات في Download/Ezoo", "Autorisez le stockage pour enregistrer les fichiers dans Download/Ezoo", "Permite el almacenamiento para guardar los archivos en Download/Ezoo", "Erlaube den Speicherzugriff, damit Dateien in Download/Ezoo gespeichert werden", "Permita o armazenamento para salvar os arquivos em Download/Ezoo", "Dosyaların Download/Ezoo'ya kaydedilmesi için depolamaya izin verin", "Разрешите доступ к хранилищу, чтобы сохранять файлы в Download/Ezoo"],
"nav_downloads": ["Downloads", "التحميلات", "Téléchargements", "Descargas", "Downloads", "Downloads", "İndirmeler", "Загрузки"],
"nav_browser": ["Browser", "المتصفح", "Navigateur", "Navegador", "Browser", "Navegador", "Tarayıcı", "Браузер"],
"nav_torrent": ["Torrent", "تورنت", "Torrent", "Torrent", "Torrent", "Torrent", "Torrent", "Торрент"],
"nav_settings": ["Settings", "الإعدادات", "Réglages", "Ajustes", "Einstellungen", "Configurações", "Ayarlar", "Настройки"],
"engine_error": ["The download engine did not start: {0}", "لم يعمل محرك التحميل: {0}", "Le moteur de téléchargement n'a pas démarré : {0}", "El motor de descargas no arrancó: {0}", "Die Download-Engine ist nicht gestartet: {0}", "O mecanismo de download não iniciou: {0}", "İndirme motoru başlamadı: {0}", "Движок загрузок не запустился: {0}"],
"tab_all": ["All", "الكل", "Tout", "Todo", "Alle", "Tudo", "Tümü", "Все"],
"tab_running": ["Running", "الجارية", "En cours", "En curso", "Laufend", "Em andamento", "Sürenler", "Активные"],
"tab_done": ["Done", "المكتملة", "Terminés", "Completadas", "Fertig", "Concluídos", "Bitenler", "Готовые"],
"search_name": ["Search by file name", "البحث باسم الملف", "Rechercher par nom de fichier", "Buscar por nombre de archivo", "Nach Dateiname suchen", "Buscar pelo nome do arquivo", "Dosya adına göre ara", "Поиск по имени файла"],
"empty_torrent": ["No torrents yet.\nShare a magnet link to Ezoo, or tap + and paste it.", "لا توجد ملفات تورنت بعد.\nشارك رابط magnet مع Ezoo، أو اضغط + والصقه.", "Aucun torrent pour l'instant.\nPartagez un lien magnet vers Ezoo, ou touchez + et collez-le.", "Aún no hay torrents.\nComparte un enlace magnet con Ezoo, o toca + y pégalo.", "Noch keine Torrents.\nTeile einen Magnet-Link mit Ezoo oder tippe auf + und füge ihn ein.", "Nenhum torrent ainda.\nCompartilhe um link magnet com o Ezoo, ou toque em + e cole.", "Henüz torrent yok.\nBir magnet bağlantısını Ezoo ile paylaşın ya da + simgesine dokunup yapıştırın.", "Торрентов пока нет.\nПоделитесь magnet-ссылкой с Ezoo или нажмите + и вставьте её."],
"empty": ["No downloads yet.\nTap + or share any link to Ezoo from any app.", "لا توجد تحميلات بعد.\nاضغط + أو شارك أي رابط مع Ezoo من أي تطبيق.", "Aucun téléchargement pour l'instant.\nTouchez + ou partagez un lien vers Ezoo depuis n'importe quelle appli.", "Aún no hay descargas.\nToca + o comparte cualquier enlace con Ezoo desde cualquier app.", "Noch keine Downloads.\nTippe auf + oder teile einen Link aus einer beliebigen App mit Ezoo.", "Nenhum download ainda.\nToque em + ou compartilhe qualquer link com o Ezoo de qualquer app.", "Henüz indirme yok.\n+ simgesine dokunun ya da herhangi bir uygulamadan Ezoo ile bir bağlantı paylaşın.", "Загрузок пока нет.\nНажмите + или поделитесь ссылкой с Ezoo из любого приложения."],
"cat_Video": ["Video", "فيديو", "Vidéo", "Vídeo", "Video", "Vídeo", "Video", "Видео"],
"cat_Music": ["Audio", "صوت", "Audio", "Audio", "Audio", "Áudio", "Ses", "Аудио"],
"cat_Compressed": ["Archive", "مضغوط", "Archive", "Comprimido", "Archiv", "Compactado", "Arşiv", "Архив"],
"cat_Programs": ["Programs", "برامج", "Programmes", "Programas", "Programme", "Programas", "Programlar", "Программы"],
"cat_Documents": ["Documents", "مستندات", "Documents", "Documentos", "Dokumente", "Documentos", "Belgeler", "Документы"],
"cat_Images": ["Images", "صور", "Images", "Imágenes", "Bilder", "Imagens", "Resimler", "Изображения"],
"cat_General": ["General", "عام", "Général", "General", "Allgemein", "Geral", "Genel", "Общее"],
"st_waiting_net": ["Waiting for the internet…", "في انتظار عودة الإنترنت…", "En attente d'Internet…", "Esperando a internet…", "Warte auf Internet…", "Aguardando a internet…", "İnternet bekleniyor…", "Ожидание интернета…"],
"st_done": ["✓ Downloaded", "✓ اكتمل", "✓ Téléchargé", "✓ Descargado", "✓ Geladen", "✓ Baixado", "✓ İndirildi", "✓ Загружено"],
"st_failed": ["Failed", "فشل", "Échec", "Falló", "Fehlgeschlagen", "Falhou", "Başarısız", "Ошибка"],
"sources": ["{0} sources", "{0} مصدر", "{0} sources", "{0} fuentes", "{0} Quellen", "{0} fontes", "{0} kaynak", "источников: {0}"],
"st_connecting": ["Connecting…", "جارٍ الاتصال…", "Connexion…", "Conectando…", "Verbinde…", "Conectando…", "Bağlanıyor…", "Подключение…"],
"st_queued": ["Waiting", "في الانتظار", "En attente", "En espera", "Wartet", "Aguardando", "Bekliyor", "В очереди"],
"st_assembling": ["Preparing the file…", "جارٍ تجهيز الملف…", "Préparation du fichier…", "Preparando el archivo…", "Datei wird vorbereitet…", "Preparando o arquivo…", "Dosya hazırlanıyor…", "Подготовка файла…"],
"st_paused": ["⏸ Paused", "⏸ متوقف مؤقتًا", "⏸ En pause", "⏸ En pausa", "⏸ Angehalten", "⏸ Pausado", "⏸ Duraklatıldı", "⏸ Приостановлено"],
"file_missing": ["The file is no longer there", "الملف غير موجود", "Le fichier n'existe plus", "El archivo ya no existe", "Die Datei ist nicht mehr da", "O arquivo não existe mais", "Dosya artık yok", "Файла больше нет"],
"no_app": ["No app on this phone opens this file", "لا يوجد تطبيق يفتح هذا الملف", "Aucune appli ne peut ouvrir ce fichier", "Ninguna app puede abrir este archivo", "Keine App kann diese Datei öffnen", "Nenhum app abre este arquivo", "Bu dosyayı açacak uygulama yok", "Нет приложения, чтобы открыть этот файл"],
"retry": ["Try again", "إعادة المحاولة", "Réessayer", "Reintentar", "Erneut versuchen", "Tentar de novo", "Yeniden dene", "Повторить"],
"resume": ["Resume", "استئناف", "Reprendre", "Reanudar", "Fortsetzen", "Retomar", "Sürdür", "Продолжить"],
"pause": ["Pause", "إيقاف مؤقت", "Pause", "Pausar", "Anhalten", "Pausar", "Duraklat", "Пауза"],
"download_again": ["Download again", "إعادة التحميل", "Télécharger à nouveau", "Descargar de nuevo", "Erneut herunterladen", "Baixar novamente", "Yeniden indir", "Скачать заново"],
"reason": ["Reason: {0}", "السبب: {0}", "Raison : {0}", "Motivo: {0}", "Grund: {0}", "Motivo: {0}", "Neden: {0}", "Причина: {0}"],
"remove": ["Remove from list", "حذف من القائمة", "Retirer de la liste", "Quitar de la lista", "Aus der Liste entfernen", "Remover da lista", "Listeden kaldır", "Убрать из списка"],
"remove_file": ["Delete with the file", "حذف مع الملف", "Supprimer avec le fichier", "Eliminar con el archivo", "Mit Datei löschen", "Excluir com o arquivo", "Dosyayla birlikte sil", "Удалить вместе с файлом"],
"share": ["Share", "مشاركة", "Partager", "Compartir", "Teilen", "Compartilhar", "Paylaş", "Поделиться"],
"open_folder": ["Open folder", "فتح المجلد", "Ouvrir le dossier", "Abrir carpeta", "Ordner öffnen", "Abrir pasta", "Klasörü aç", "Открыть папку"],
"no_folder_app": ["No app here opens folders. The file is in: {0}", "لا يوجد تطبيق يفتح المجلدات. الملف موجود في: {0}", "Aucune appli n'ouvre les dossiers. Le fichier est dans : {0}", "Ninguna app abre carpetas. El archivo está en: {0}", "Keine App öffnet Ordner. Die Datei liegt in: {0}", "Nenhum app abre pastas. O arquivo está em: {0}", "Klasörleri açan uygulama yok. Dosya şurada: {0}", "Нет приложения для папок. Файл находится в: {0}"],
"not_saved": ["Not saved: {0}", "لم يُحفظ: {0}", "Non enregistré : {0}", "No se guardó: {0}", "Nicht gespeichert: {0}", "Não salvo: {0}", "Kaydedilmedi: {0}", "Не сохранено: {0}"],
"adblock_browser": ["Ad blocking in the browser", "حجب الإعلانات في المتصفح", "Blocage des publicités du navigateur", "Bloqueo de anuncios del navegador", "Werbeblocker im Browser", "Bloqueio de anúncios no navegador", "Tarayıcıda reklam engelleme", "Блокировка рекламы в браузере"],
"adblock_browser_sub": ["{0} ads blocked · lists and allowed sites ›", "حُجب {0} إعلان · القوائم والمواقع المسموح بها ‹", "{0} publicités bloquées · listes et sites autorisés ›", "{0} anuncios bloqueados · listas y sitios permitidos ›", "{0} Werbungen blockiert · Listen und erlaubte Seiten ›", "{0} anúncios bloqueados · listas e sites permitidos ›", "{0} reklam engellendi · listeler ve izinli siteler ›", "Заблокировано: {0} · списки и разрешённые сайты ›"],
"save_folder_tap": ["Save folder · tap to change", "مكان الحفظ · اضغط لتغييره", "Dossier d'enregistrement · touchez pour changer", "Carpeta de guardado · toca para cambiar", "Speicherordner · zum Ändern tippen", "Pasta de salvamento · toque para mudar", "Kayıt klasörü · değiştirmek için dokunun", "Папка сохранения · нажмите, чтобы изменить"],
"default_folder": ["Back to the default folder (Download / Ezoo)", "العودة إلى المكان الافتراضي (Download / Ezoo)", "Revenir au dossier par défaut (Download / Ezoo)", "Volver a la carpeta predeterminada (Download / Ezoo)", "Zurück zum Standardordner (Download / Ezoo)", "Voltar à pasta padrão (Download / Ezoo)", "Varsayılan klasöre dön (Download / Ezoo)", "Вернуть папку по умолчанию (Download / Ezoo)"],
"cat_folders": ["Each kind in its own folder", "كل نوع في مجلد مستقل", "Chaque type dans son dossier", "Cada tipo en su carpeta", "Jede Art in eigenem Ordner", "Cada tipo em sua pasta", "Her tür kendi klasöründe", "Каждый тип в своей папке"],
"cat_folders_sub": ["Video, audio, programs… each in a folder inside the save folder", "الفيديو والصوت والبرامج… كلٌّ في مجلد داخل مكان الحفظ", "Vidéo, audio, programmes… chacun dans un dossier du dossier d'enregistrement", "Vídeo, audio, programas… cada uno en una carpeta dentro de la de guardado", "Video, Audio, Programme… jeweils in einem Ordner im Speicherordner", "Vídeo, áudio, programas… cada um numa pasta dentro da pasta de salvamento", "Video, ses, programlar… her biri kayıt klasöründe ayrı bir klasörde", "Видео, аудио, программы… каждый в папке внутри папки сохранения"],
"conn_per_file": ["Connections per file", "عدد الاتصالات للملف الواحد", "Connexions par fichier", "Conexiones por archivo", "Verbindungen pro Datei", "Conexões por arquivo", "Dosya başına bağlantı", "Соединений на файл"],
"at_once": ["Downloads at the same time", "التحميلات في الوقت نفسه", "Téléchargements simultanés", "Descargas a la vez", "Gleichzeitige Downloads", "Downloads ao mesmo tempo", "Aynı anda indirmeler", "Одновременных загрузок"],
"no_limit": ["No limit", "بلا حد", "Sans limite", "Sin límite", "Unbegrenzt", "Sem limite", "Sınırsız", "Без ограничений"],
"videos": ["Videos", "الفيديوهات", "Vidéos", "Vídeos", "Videos", "Vídeos", "Videolar", "Видео"],
"version": ["Version {0} · test build", "الإصدار {0} · نسخة تجريبية", "Version {0} · version d'essai", "Versión {0} · versión de prueba", "Version {0} · Testversion", "Versão {0} · versão de teste", "Sürüm {0} · deneme sürümü", "Версия {0} · тестовая сборка"],
"language": ["Language", "اللغة", "Langue", "Idioma", "Sprache", "Idioma", "Dil", "Язык"],
"lists_loading": ["Preparing the protection lists…", "جارٍ تجهيز قوائم الحماية…", "Préparation des listes de protection…", "Preparando las listas de protección…", "Schutzlisten werden vorbereitet…", "Preparando as listas de proteção…", "Koruma listeleri hazırlanıyor…", "Подготовка списков защиты…"],
"lists_updating": ["Updating the protection lists…", "جارٍ تحديث قوائم الحماية…", "Mise à jour des listes de protection…", "Actualizando las listas de protección…", "Schutzlisten werden aktualisiert…", "Atualizando as listas de proteção…", "Koruma listeleri güncelleniyor…", "Обновление списков защиты…"],
"lists_failed": ["Could not update the lists (no internet?)", "تعذّر تحديث القوائم (هل الإنترنت متصل؟)", "Impossible de mettre à jour les listes (pas d'Internet ?)", "No se pudieron actualizar las listas (¿sin internet?)", "Listen konnten nicht aktualisiert werden (kein Internet?)", "Não foi possível atualizar as listas (sem internet?)", "Listeler güncellenemedi (internet yok mu?)", "Не удалось обновить списки (нет интернета?)"],
"upd_title": ["Updates", "التحديثات", "Mises à jour", "Actualizaciones", "Updates", "Atualizações", "Güncellemeler", "Обновления"],
"upd_check": ["Check for updates", "البحث عن تحديثات", "Rechercher des mises à jour", "Buscar actualizaciones", "Nach Updates suchen", "Procurar atualizações", "Güncellemeleri denetle", "Проверить обновления"],
"upd_checking": ["Checking for updates…", "جارٍ البحث عن تحديثات…", "Recherche de mises à jour…", "Buscando actualizaciones…", "Suche nach Updates…", "Procurando atualizações…", "Güncellemeler denetleniyor…", "Поиск обновлений…"],
"upd_latest": ["You have the latest version ({0})", "لديك أحدث إصدار ({0})", "Vous avez la dernière version ({0})", "Tienes la última versión ({0})", "Du hast die neueste Version ({0})", "Você tem a versão mais recente ({0})", "En son sürüme sahipsiniz ({0})", "У вас последняя версия ({0})"],
"upd_downloading": ["Downloading version {0}… {1}", "جارٍ تحميل الإصدار {0}… {1}", "Téléchargement de la version {0}… {1}", "Descargando la versión {0}… {1}", "Version {0} wird geladen… {1}", "Baixando a versão {0}… {1}", "{0} sürümü indiriliyor… {1}", "Загрузка версии {0}… {1}"],
"upd_ready": ["Version {0} is ready to install", "الإصدار {0} جاهز للتثبيت", "La version {0} est prête à être installée", "La versión {0} está lista para instalarse", "Version {0} ist bereit zur Installation", "A versão {0} está pronta para instalar", "{0} sürümü kuruluma hazır", "Версия {0} готова к установке"],
"upd_install": ["Install now", "التثبيت الآن", "Installer maintenant", "Instalar ahora", "Jetzt installieren", "Instalar agora", "Şimdi kur", "Установить сейчас"],
"upd_installing": ["Installing the update…", "جارٍ تثبيت التحديث…", "Installation de la mise à jour…", "Instalando la actualización…", "Update wird installiert…", "Instalando a atualização…", "Güncelleme kuruluyor…", "Установка обновления…"],
"upd_failed": ["The update did not work: {0}", "تعذّر التحديث: {0}", "La mise à jour a échoué : {0}", "La actualización falló: {0}", "Das Update hat nicht geklappt: {0}", "A atualização falhou: {0}", "Güncelleme yapılamadı: {0}", "Обновление не удалось: {0}"],
"upd_allow": ["Allow Ezoo Download to install updates, then tap \"Install now\"", "اسمح لـ Ezoo Download بتثبيت التحديثات، ثم اضغط \"التثبيت الآن\"", "Autorisez Ezoo Download à installer les mises à jour, puis touchez « Installer maintenant »", "Permite a Ezoo Download instalar actualizaciones y toca «Instalar ahora»", "Erlaube Ezoo Download, Updates zu installieren, und tippe auf „Jetzt installieren“", "Permita que o Ezoo Download instale atualizações e toque em \"Instalar agora\"", "Ezoo Download'ın güncelleme kurmasına izin verin, sonra \"Şimdi kur\"a dokunun", "Разрешите Ezoo Download устанавливать обновления и нажмите «Установить сейчас»"],
"n_upd_title": ["Ezoo Download update", "تحديث Ezoo Download", "Mise à jour d'Ezoo Download", "Actualización de Ezoo Download", "Ezoo Download-Update", "Atualização do Ezoo Download", "Ezoo Download güncellemesi", "Обновление Ezoo Download"],
"n_upd_text": ["Tap to install version {0}", "اضغط لتثبيت الإصدار {0}", "Touchez pour installer la version {0}", "Toca para instalar la versión {0}", "Tippen, um Version {0} zu installieren", "Toque para instalar a versão {0}", "{0} sürümünü kurmak için dokunun", "Нажмите, чтобы установить версию {0}"],
"share_with": ["Share with", "مشاركة عبر", "Partager avec", "Compartir con", "Teilen mit", "Compartilhar com", "Şununla paylaş", "Поделиться через"],
}

# shown by Android itself (the share menu, notification channels)
XML = {
"share_label": ["Download with Ezoo", "التحميل بـ Ezoo", "Télécharger avec Ezoo", "Descargar con Ezoo", "Mit Ezoo herunterladen", "Baixar com o Ezoo", "Ezoo ile indir", "Скачать с Ezoo"],
"ch_progress": ["Downloads in progress", "التحميلات الجارية", "Téléchargements en cours", "Descargas en curso", "Laufende Downloads", "Downloads em andamento", "Süren indirmeler", "Текущие загрузки"],
"ch_done": ["Finished downloads", "التحميلات المكتملة", "Téléchargements terminés", "Descargas completadas", "Fertige Downloads", "Downloads concluídos", "Biten indirmeler", "Завершённые загрузки"],
}

def kt(s):
    return '"' + s.replace('\\', '\\\\').replace('"', '\\"').replace('\n', '\\n').replace('$', '\\$') + '"'

here = os.path.dirname(os.path.abspath(__file__))
app = os.path.join(here, "..", "app", "src", "main")
for k, v in {**T, **XML}.items():
    assert len(v) == len(LANGS), k
out = ["package com.ezoo.download", "", "// Made by android/tools/strings.py: change the texts there.", "",
       "internal val LANGS = listOf(" + ", ".join(kt(l) for l in LANGS) + ")", "",
       "internal val TEXTS: Map<String, Array<String>> = mapOf("]
for k, v in T.items():
    out.append(f"    {kt(k)} to arrayOf(" + ", ".join(kt(x) for x in v) + "),")
out.append(")")
open(os.path.join(app, "java/com/ezoo/download/Strings.kt"), "w").write("\n".join(out) + "\n")

from xml.sax.saxutils import escape
for i, l in enumerate(LANGS):
    d = os.path.join(app, "res", "values" if l == "en" else f"values-{l}")
    os.makedirs(d, exist_ok=True)
    lines = ['<?xml version="1.0" encoding="utf-8"?>', "<resources>"]
    if l == "en":
        lines.append('    <string name="app_name">Ezoo Download</string>')
    for k, v in XML.items():
        lines.append(f'    <string name="{k}">' + escape(v[i]).replace("'", "\\'") + "</string>")
    lines.append("</resources>")
    open(os.path.join(d, "strings.xml"), "w").write("\n".join(lines) + "\n")
print(len(T), "texts,", len(LANGS), "languages")
