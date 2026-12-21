// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//
// Experimental AltUI localized strings (WIP). ES5 for vendor Qt 5.4.
// Covers the 26 shipped AppHomeScreen locales (en-au/en-gb share English,
// es-NA shares Spanish, fr-NA French, pt-BR Portuguese, norwe Norwegian).
.pragma library

var LANGUAGE_TAG = {
    1: "ko",
    2: "en",
    3: "en",
    4: "zh",
    5: "zh",
    6: "fr",
    7: "es",
    8: "en",
    9: "cs",
    10: "da",
    11: "de",
    12: "it",
    13: "nl",
    14: "pl",
    15: "pt",
    16: "ru",
    17: "sk",
    18: "sv",
    19: "tr",
    20: "fr",
    21: "es",
    22: "no",
    23: "fi",
    24: "pt",
    25: "hu",
    26: "en",
    27: "en",
    28: "el",
    29: "uk",
    30: "sl",
    31: "bg",
    32: "hr",
    33: "ro"
}

var TEXT = {
    en: {
        saving: "Saving layout…",
        saved: "Layout saved",
        tapIcon: "Tap an icon, then tap its new position",
        move: "Move %1 - tap its new position",
        pickDest: "Tap the new position for the selected icon",
        notSaved: "Not saved",
        saveFailed: "Could not save to the host layout file",
        noSlot: "No free slot on that page",
        fileChanged: "Layout file changed; edit cancelled",
        configError: "AltUI config error; using defaults",
        overflow: "Too many icons for this screen; stock order shown",
        homeCollision: "Home cell collides with a package tile",
        fixedTile: "Package and Home tiles stay fixed"
    },
    bg: {
        saving: "Запазване на оформлението…",
        saved: "Оформлението е запазено",
        tapIcon: "Докоснете икона, след което новата ѝ позиция",
        move: "Преместване на %1 - докоснете новата позиция",
        pickDest: "Докоснете новата позиция за избраната икона",
        notSaved: "Не е запазено",
        saveFailed: "Неуспешно записване във файла на хоста",
        noSlot: "Няма свободно място на тази страница",
        fileChanged: "Файлът се промени; редакцията е отменена",
        configError: "Грешка в конфигурацията на AltUI; използват се стойности по подразбиране",
        overflow: "Твърде много икони за този екран; показана е стандартната подредба",
        homeCollision: "Клетката Home се застъпва с плочка на пакет",
        fixedTile: "Плочките на пакетите и Home остават фиксирани"
    },
    cs: {
        saving: "Ukládání rozvržení…",
        saved: "Rozvržení uloženo",
        tapIcon: "Klepněte na ikonu a poté na její nové místo",
        move: "Přesunout %1 - klepněte na nové místo",
        pickDest: "Klepněte na nové místo vybrané ikony",
        notSaved: "Neuloženo",
        saveFailed: "Uložení do souboru rozvržení hostitele se nezdařilo",
        noSlot: "Na této stránce není volné místo",
        fileChanged: "Soubor rozvržení se změnil; úprava zrušena",
        configError: "Chyba konfigurace AltUI; použity výchozí hodnoty",
        overflow: "Příliš mnoho ikon pro tuto obrazovku; zobrazeno výchozí pořadí",
        homeCollision: "Buňka Home se překrývá s dlaždicí balíčku",
        fixedTile: "Dlaždice balíčků a Home zůstávají pevné"
    },
    da: {
        saving: "Gemmer layout…",
        saved: "Layout gemt",
        tapIcon: "Tryk på et ikon, og tryk derefter på den nye placering",
        move: "Flyt %1 - tryk på den nye placering",
        pickDest: "Tryk på den nye placering til det valgte ikon",
        notSaved: "Ikke gemt",
        saveFailed: "Kunne ikke gemme i værtslayoutfilen",
        noSlot: "Ingen ledig plads på siden",
        fileChanged: "Layoutfilen blev ændret; redigering annulleret",
        configError: "AltUI-konfigurationsfejl; standarder bruges",
        overflow: "For mange ikoner til denne skærm; standardrækkefølge vises",
        homeCollision: "Startcellen overlapper en pakkefelt",
        fixedTile: "Pakke- og Home-felter forbliver faste"
    },
    de: {
        saving: "Layout wird gespeichert…",
        saved: "Layout gespeichert",
        tapIcon: "Tippen Sie auf ein Symbol und dann auf die neue Position",
        move: "%1 verschieben - neue Position antippen",
        pickDest: "Neue Position für das ausgewählte Symbol antippen",
        notSaved: "Nicht gespeichert",
        saveFailed: "Speichern in der Host-Layoutdatei fehlgeschlagen",
        noSlot: "Kein freier Platz auf dieser Seite",
        fileChanged: "Layoutdatei geändert; Bearbeitung abgebrochen",
        configError: "AltUI-Konfigurationsfehler; Standardwerte aktiv",
        overflow: "Zu viele Symbole für diesen Bildschirm; Standardreihenfolge",
        homeCollision: "Home-Zelle überschneidet eine Paketkachel",
        fixedTile: "Paket- und Home-Kacheln bleiben fest"
    },
    el: {
        saving: "Αποθήκευση διάταξης…",
        saved: "Η διάταξη αποθηκεύτηκε",
        tapIcon: "Αγγίξτε ένα εικονίδιο και μετά τη νέα του θέση",
        move: "Μετακίνηση %1 - αγγίξτε τη νέα θέση",
        pickDest: "Αγγίξτε τη νέα θέση για το επιλεγμένο εικονίδιο",
        notSaved: "Δεν αποθηκεύτηκε",
        saveFailed: "Αποτυχία αποθήκευσης στο αρχείο διάταξης του κεντρικού υπολογιστή",
        noSlot: "Δεν υπάρχει ελεύθερη θέση σε αυτή τη σελίδα",
        fileChanged: "Το αρχείο διάταξης άλλαξε· η επεξεργασία ακυρώθηκε",
        configError: "Σφάλμα ρυθμίσεων AltUI· χρήση προεπιλογών",
        overflow: "Πάρα πολλά εικονίδια για αυτήν την οθόνη· εμφάνιση αρχικής σειράς",
        homeCollision: "Το κελί Home συγκρούεται με πλακίδιο πακέτου",
        fixedTile: "Τα πλακίδια πακέτων και Home παραμένουν σταθερά"
    },
    es: {
        saving: "Guardando diseño…",
        saved: "Diseño guardado",
        tapIcon: "Toque un icono y luego su nueva posición",
        move: "Mover %1 - toque la nueva posición",
        pickDest: "Toque la nueva posición del icono seleccionado",
        notSaved: "No guardado",
        saveFailed: "No se pudo guardar en el archivo de diseño del host",
        noSlot: "No hay espacio libre en esa página",
        fileChanged: "El archivo de diseño cambió; edición cancelada",
        configError: "Error de configuración de AltUI; usando valores predeterminados",
        overflow: "Demasiados iconos para esta pantalla; se muestra el orden original",
        homeCollision: "La celda Home se superpone a un mosaico de paquete",
        fixedTile: "Los mosaicos de paquetes y Home permanecen fijos"
    },
    fi: {
        saving: "Tallennetaan asettelua…",
        saved: "Asettelu tallennettu",
        tapIcon: "Napauta kuvaketta ja sitten sen uutta sijaintia",
        move: "Siirrä %1 - napauta uutta sijaintia",
        pickDest: "Napauta valitun kuvakkeen uutta sijaintia",
        notSaved: "Ei tallennettu",
        saveFailed: "Tallennus isäntälaitteen asettelutiedostoon epäonnistui",
        noSlot: "Tällä sivulla ei ole vapaata paikkaa",
        fileChanged: "Asettelutiedosto muuttui; muokkaus peruutettu",
        configError: "AltUI-asetusvirhe; käytetään oletuksia",
        overflow: "Liian monta kuvaketta tälle näytölle; näytetään alkuperäinen järjestys",
        homeCollision: "Home-solu törmää pakettilaattaan",
        fixedTile: "Paketti- ja Home-laatat pysyvät kiinteinä"
    },
    fr: {
        saving: "Enregistrement de la disposition…",
        saved: "Disposition enregistrée",
        tapIcon: "Touchez une icône, puis sa nouvelle position",
        move: "Déplacer %1 - touchez la nouvelle position",
        pickDest: "Touchez la nouvelle position de l'icône sélectionnée",
        notSaved: "Non enregistré",
        saveFailed: "Impossible d'enregistrer dans le fichier de disposition de l'hôte",
        noSlot: "Aucun emplacement libre sur cette page",
        fileChanged: "Fichier de disposition modifié ; édition annulée",
        configError: "Erreur de configuration AltUI ; valeurs par défaut utilisées",
        overflow: "Trop d'icônes pour cet écran ; ordre d'origine affiché",
        homeCollision: "La cellule Home chevauche une tuile de package",
        fixedTile: "Les tuiles Package et Home restent fixes"
    },
    hr: {
        saving: "Spremanje rasporeda…",
        saved: "Raspored spremljen",
        tapIcon: "Dodirnite ikonu, zatim njezino novo mjesto",
        move: "Premjesti %1 - dodirnite novo mjesto",
        pickDest: "Dodirnite novo mjesto odabrane ikone",
        notSaved: "Nije spremljeno",
        saveFailed: "Neuspješno spremanje u datoteku rasporeda hosta",
        noSlot: "Nema slobodnog mjesta na ovoj stranici",
        fileChanged: "Datoteka rasporeda je promijenjena; uređivanje otkazano",
        configError: "Pogreška konfiguracije AltUI; korištenje zadanih vrijednosti",
        overflow: "Previše ikona za ovaj zaslon; prikazan je početni redoslijed",
        homeCollision: "Ćelija Home preklapa se s pločicom paketa",
        fixedTile: "Pločice paketa i Home ostaju fiksne"
    },
    hu: {
        saving: "Elrendezés mentése…",
        saved: "Elrendezés mentve",
        tapIcon: "Koppintson egy ikonra, majd az új helyére",
        move: "%1 áthelyezése - koppintson az új helyre",
        pickDest: "Koppintson a kiválasztott ikon új helyére",
        notSaved: "Nincs mentve",
        saveFailed: "Nem sikerült menteni a gazdagép elrendezésfájljába",
        noSlot: "Nincs szabad hely ezen az oldalon",
        fileChanged: "Az elrendezésfájl módosult; a szerkesztés megszakítva",
        configError: "AltUI konfigurációs hiba; alapértelmezések használata",
        overflow: "Túl sok ikon ehhez a képernyőhöz; alapértelmezett sorrend látható",
        homeCollision: "A Home cella ütközik egy csomagcsempével",
        fixedTile: "A csomag- és Home-csempék rögzítettek maradnak"
    },
    it: {
        saving: "Salvataggio layout…",
        saved: "Layout salvato",
        tapIcon: "Tocca un'icona, poi la sua nuova posizione",
        move: "Sposta %1 - tocca la nuova posizione",
        pickDest: "Tocca la nuova posizione dell'icona selezionata",
        notSaved: "Non salvato",
        saveFailed: "Impossibile salvare nel file di layout dell'host",
        noSlot: "Nessuno spazio libero in questa pagina",
        fileChanged: "File di layout modificato; modifica annullata",
        configError: "Errore di configurazione AltUI; uso dei valori predefiniti",
        overflow: "Troppe icone per questo schermo; mostrato l'ordine originale",
        homeCollision: "La cella Home si sovrappone a un riquadro del pacchetto",
        fixedTile: "I riquadri Pacchetti e Home restano fissi"
    },
    ko: {
        saving: "레이아웃 저장 중…",
        saved: "레이아웃 저장됨",
        tapIcon: "아이콘을 누른 다음 새 위치를 누르세요",
        move: "%1 이동 - 새 위치를 누르세요",
        pickDest: "선택한 아이콘의 새 위치를 누르세요",
        notSaved: "저장되지 않음",
        saveFailed: "호스트 레이아웃 파일에 저장하지 못했습니다",
        noSlot: "이 페이지에 빈 자리가 없습니다",
        fileChanged: "레이아웃 파일이 변경되어 편집이 취소되었습니다",
        configError: "AltUI 구성 오류; 기본값을 사용합니다",
        overflow: "이 화면에 아이콘이 너무 많아 기본 순서를 표시합니다",
        homeCollision: "Home 셀이 패키지 타일과 겹칩니다",
        fixedTile: "패키지 및 Home 타일은 고정되어 있습니다"
    },
    nl: {
        saving: "Lay-out opslaan…",
        saved: "Lay-out opgeslagen",
        tapIcon: "Tik op een pictogram en daarna op de nieuwe positie",
        move: "%1 verplaatsen - tik op de nieuwe positie",
        pickDest: "Tik op de nieuwe positie van het geselecteerde pictogram",
        notSaved: "Niet opgeslagen",
        saveFailed: "Kan niet opslaan in het host-lay-outbestand",
        noSlot: "Geen vrije plek op deze pagina",
        fileChanged: "Lay-outbestand gewijzigd; bewerken geannuleerd",
        configError: "AltUI-configuratiefout; standaardwaarden gebruikt",
        overflow: "Te veel pictogrammen voor dit scherm; oorspronkelijke volgorde getoond",
        homeCollision: "Home-cel overlapt een pakkettegel",
        fixedTile: "Pakket- en Home-tegels blijven vast"
    },
    no: {
        saving: "Lagrer layout…",
        saved: "Layout lagret",
        tapIcon: "Trykk på et ikon, og deretter på den nye plasseringen",
        move: "Flytt %1 - trykk på den nye plasseringen",
        pickDest: "Trykk på den nye plasseringen for det valgte ikonet",
        notSaved: "Ikke lagret",
        saveFailed: "Kunne ikke lagre i vertens layoutfil",
        noSlot: "Ingen ledig plass på denne siden",
        fileChanged: "Layoutfilen ble endret; redigering avbrutt",
        configError: "AltUI-konfigurasjonsfeil; bruker standardverdier",
        overflow: "For mange ikoner for denne skjermen; opprinnelig rekkefølge vises",
        homeCollision: "Home-cellen overlapper en pakkeflate",
        fixedTile: "Pakke- og Home-flater forblir faste"
    },
    pl: {
        saving: "Zapisywanie układu…",
        saved: "Układ zapisany",
        tapIcon: "Dotknij ikony, a następnie jej nowej pozycji",
        move: "Przenieś %1 - dotknij nowej pozycji",
        pickDest: "Dotknij nowej pozycji wybranej ikony",
        notSaved: "Nie zapisano",
        saveFailed: "Nie udało się zapisać w pliku układu hosta",
        noSlot: "Brak wolnego miejsca na tej stronie",
        fileChanged: "Plik układu zmieniono; edycję anulowano",
        configError: "Błąd konfiguracji AltUI; użyto domyślnych ustawień",
        overflow: "Zbyt wiele ikon na tym ekranie; pokazano oryginalną kolejność",
        homeCollision: "Komórka Home pokrywa się z kaflem pakietu",
        fixedTile: "Kafle pakietów i Home pozostają stałe"
    },
    pt: {
        saving: "Salvando layout…",
        saved: "Layout salvo",
        tapIcon: "Toque em um ícone e depois na nova posição",
        move: "Mover %1 - toque na nova posição",
        pickDest: "Toque na nova posição do ícone selecionado",
        notSaved: "Não salvo",
        saveFailed: "Não foi possível salvar no arquivo de layout do host",
        noSlot: "Não há espaço livre nesta página",
        fileChanged: "Arquivo de layout alterado; edição cancelada",
        configError: "Erro de configuração do AltUI; usando padrões",
        overflow: "Muitos ícones para esta tela; ordem original exibida",
        homeCollision: "A célula Home sobrepõe um bloco de pacote",
        fixedTile: "Os blocos Pacotes e Home permanecem fixos"
    },
    ro: {
        saving: "Se salvează aspectul…",
        saved: "Aspect salvat",
        tapIcon: "Atingeți o pictogramă, apoi noua poziție",
        move: "Mută %1 - atingeți noua poziție",
        pickDest: "Atingeți noua poziție pentru pictograma selectată",
        notSaved: "Nesalvat",
        saveFailed: "Nu s-a putut salva în fișierul de aspect al gazdei",
        noSlot: "Nu există spațiu liber pe această pagină",
        fileChanged: "Fișierul de aspect s-a schimbat; editarea a fost anulată",
        configError: "Eroare de configurare AltUI; se folosesc valorile implicite",
        overflow: "Prea multe pictograme pentru acest ecran; se afișează ordinea inițială",
        homeCollision: "Celula Home se suprapune cu o placă de pachet",
        fixedTile: "Plăcile Pachete și Home rămân fixe"
    },
    ru: {
        saving: "Сохранение макета…",
        saved: "Макет сохранён",
        tapIcon: "Коснитесь значка, затем его нового места",
        move: "Переместить %1 - коснитесь нового места",
        pickDest: "Коснитесь нового места выбранного значка",
        notSaved: "Не сохранено",
        saveFailed: "Не удалось сохранить в файл макета хоста",
        noSlot: "На этой странице нет свободного места",
        fileChanged: "Файл макета изменён; редактирование отменено",
        configError: "Ошибка конфигурации AltUI; используются значения по умолчанию",
        overflow: "Слишком много значков для этого экрана; показан исходный порядок",
        homeCollision: "Ячейка Home перекрывает плитку пакета",
        fixedTile: "Плитки пакетов и Home остаются закреплёнными"
    },
    sk: {
        saving: "Ukladanie rozvrhnutia…",
        saved: "Rozvrhnutie uložené",
        tapIcon: "Klepnite na ikonu a potom na jej nové miesto",
        move: "Presunúť %1 - klepnite na nové miesto",
        pickDest: "Klepnite na nové miesto vybranej ikony",
        notSaved: "Neuložené",
        saveFailed: "Uloženie do súboru rozvrhnutia hostiteľa zlyhalo",
        noSlot: "Na tejto stránke nie je voľné miesto",
        fileChanged: "Súbor rozvrhnutia sa zmenil; úprava zrušená",
        configError: "Chyba konfigurácie AltUI; použité predvolené hodnoty",
        overflow: "Príliš veľa ikon pre túto obrazovku; zobrazené pôvodné poradie",
        homeCollision: "Bunka Home sa prekrýva s dlaždicou balíka",
        fixedTile: "Dlaždice balíkov a Home zostávajú pevné"
    },
    sl: {
        saving: "Shranjevanje postavitve…",
        saved: "Postavitev shranjena",
        tapIcon: "Dotaknite se ikone, nato njenega novega položaja",
        move: "Premakni %1 - dotaknite se novega položaja",
        pickDest: "Dotaknite se novega položaja izbrane ikone",
        notSaved: "Ni shranjeno",
        saveFailed: "Shranjevanje v datoteko postavitve gostitelja ni uspelo",
        noSlot: "Na tej strani ni prostega mesta",
        fileChanged: "Datoteka postavitve se je spremenila; urejanje preklicano",
        configError: "Napaka konfiguracije AltUI; uporabljene privzete vrednosti",
        overflow: "Preveč ikon za ta zaslon; prikazan je prvotni vrstni red",
        homeCollision: "Celica Home se prekriva s ploščico paketa",
        fixedTile: "Ploščice paketov in Home ostanejo fiksne"
    },
    sv: {
        saving: "Sparar layout…",
        saved: "Layout sparat",
        tapIcon: "Tryck på en ikon och sedan på dess nya plats",
        move: "Flytta %1 - tryck på den nya platsen",
        pickDest: "Tryck på den nya platsen för den valda ikonen",
        notSaved: "Inte sparat",
        saveFailed: "Kunde inte spara i värdens layoutfil",
        noSlot: "Ingen ledig plats på den här sidan",
        fileChanged: "Layoutfilen ändrades; redigering avbröts",
        configError: "AltUI-konfigurationsfel; standardvärden används",
        overflow: "För många ikoner för den här skärmen; ursprunglig ordning visas",
        homeCollision: "Home-cellen överlappar en paketruta",
        fixedTile: "Paket- och Home-rutor förblir fasta"
    },
    tr: {
        saving: "Düzen kaydediliyor…",
        saved: "Düzen kaydedildi",
        tapIcon: "Bir simgeye, ardından yeni konumuna dokunun",
        move: "%1 taşı - yeni konumuna dokunun",
        pickDest: "Seçili simgenin yeni konumuna dokunun",
        notSaved: "Kaydedilmedi",
        saveFailed: "Ana makine düzen dosyasına kaydedilemedi",
        noSlot: "Bu sayfada boş yer yok",
        fileChanged: "Düzen dosyası değişti; düzenleme iptal edildi",
        configError: "AltUI yapılandırma hatası; varsayılanlar kullanılıyor",
        overflow: "Bu ekran için çok fazla simge; özgün sıra gösteriliyor",
        homeCollision: "Home hücresi bir paket kutucuğuyla çakışıyor",
        fixedTile: "Paket ve Home kutucukları sabit kalır"
    },
    uk: {
        saving: "Збереження макета…",
        saved: "Макет збережено",
        tapIcon: "Торкніться значка, потім його нового місця",
        move: "Перемістити %1 - торкніться нового місця",
        pickDest: "Торкніться нового місця вибраного значка",
        notSaved: "Не збережено",
        saveFailed: "Не вдалося зберегти у файл макета хоста",
        noSlot: "На цій сторінці немає вільного місця",
        fileChanged: "Файл макета змінено; редагування скасовано",
        configError: "Помилка конфігурації AltUI; використано типові значення",
        overflow: "Забагато значків для цього екрана; показано початковий порядок",
        homeCollision: "Комірка Home перекриває плитку пакунка",
        fixedTile: "Плитки пакунків і Home залишаються фіксованими"
    },
    zh: {
        saving: "正在保存布局…",
        saved: "布局已保存",
        tapIcon: "点按一个图标，然后点按其新位置",
        move: "移动 %1 - 点按新位置",
        pickDest: "点按所选图标的新位置",
        notSaved: "未保存",
        saveFailed: "无法保存到主机布局文件",
        noSlot: "此页面没有空位",
        fileChanged: "布局文件已更改；编辑已取消",
        configError: "AltUI 配置错误；正在使用默认值",
        overflow: "此屏幕图标过多；显示原始顺序",
        homeCollision: "Home 单元格与软件包磁贴重叠",
        fixedTile: "软件包和 Home 磁贴保持固定"
    }
}

function tagForLanguage(languageId) {
    if (LANGUAGE_TAG[languageId] !== undefined)
        return LANGUAGE_TAG[languageId]
    return "en"
}

function tr(key, languageId, arg) {
    var table = TEXT[tagForLanguage(languageId)] || TEXT.en
    var value = table[key]
    if (value === undefined)
        value = TEXT.en[key]
    if (value === undefined)
        value = key
    if (arg !== undefined && arg !== null)
        value = value.replace("%1", String(arg))
    return value
}

function localeTags() {
    var out = []
    for (var k in TEXT) {
        if (TEXT.hasOwnProperty(k))
            out.push(k)
    }
    return out
}

function tagComplete(tag) {
    var table = TEXT[tag]
    if (!table)
        return false
    for (var key in TEXT.en) {
        if (TEXT.en.hasOwnProperty(key) && !table[key])
            return false
    }
    return true
}
