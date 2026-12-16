// UI strings in the five languages Hoppin supports.
// Japanese and Traditional Chinese quote with 「」, Simplified Chinese with “”,
// Korean uses Latin punctuation.

export const LOCALES = ['ja', 'en', 'zh-Hans', 'zh-Hant', 'ko'] as const;
export type Locale = (typeof LOCALES)[number];

export const LOCALE_NAMES: Record<Locale, string> = {
  ja: '日本語',
  en: 'English',
  'zh-Hans': '简体中文',
  'zh-Hant': '繁體中文',
  ko: '한국어',
};

const en = {
  'nav.inspect': 'Check a file',
  'drop.title': 'Check how Hoppin reads a file',
  'drop.body':
    'Drop a CSV or TSV file to see the encoding and delimiter Hoppin detects, the column types and the first 200 rows. The file stays on this computer.',
  'drop.choose': 'Choose a file',
  'drop.release': 'Release to check this file',
  'drop.encodings': 'Encodings',
  'drop.excel': 'Excel files are read from version 0.2.0. Save the sheet as CSV for now.',
  'loading': 'Reading',
  'result.another': 'Another file',
  'result.period': 'Period {period}',
  'result.size': '{size}',
  'result.readIn': 'read in {ms} ms',
  'stamp.label': 'Read as',
  'conf.high': 'Certain',
  'conf.medium': 'Likely',
  'conf.low': 'Uncertain',
  'reason.specified': 'Set by you',
  'reason.byte order mark': 'Byte order mark at the start',
  'reason.ASCII only': 'Only ASCII characters',
  'reason.valid UTF-8': 'Valid UTF-8 throughout',
  'reason.UTF-16 byte pattern': 'UTF-16 byte pattern',
  'reason.only encoding without invalid bytes': 'The only encoding without invalid bytes',
  'reason.character statistics': 'Chosen from character statistics',
  'reason.fewest invalid bytes (file may be damaged)': 'Fewest invalid bytes. The file may be damaged',
  'alternatives': 'Also readable as {list}',
  'stat.rows': 'Rows',
  'stat.invalid': 'Rows set aside',
  'stat.mojibake': 'Possible mojibake',
  'stat.columns': 'Columns',
  'opt.title': 'Reading',
  'opt.encoding': 'Encoding',
  'opt.delimiter': 'Delimiter',
  'opt.auto': 'Detect',
  'opt.auto.value': 'Detect ({value})',
  'delim.,': 'Comma',
  'delim.\t': 'Tab',
  'delim.;': 'Semicolon',
  'delim.|': 'Pipe',
  'header.yes': 'First row is the header',
  'header.no': 'No header row',
  'preview.title': 'First rows',
  'preview.count': '{shown} of {total}',
  'preview.line': 'Line',
  'columns.title': 'Columns',
  'columns.name': 'Name',
  'columns.type': 'Type',
  'columns.empty': 'Empty',
  'columns.maxlen': 'Longest',
  'columns.precision': 'NUMBER({p}, {s})',
  'type.empty': 'empty',
  'type.boolean': 'boolean',
  'type.integer': 'integer',
  'type.decimal': 'decimal',
  'type.date': 'date',
  'type.timestamp': 'timestamp',
  'type.string': 'text',
  'issues.title': 'To check',
  'issues.none': 'Nothing to check. Every row has the expected number of fields.',
  'issues.lowconf': 'The encoding guess is uncertain. Choose the encoding under Reading if the text looks wrong.',
  'issues.invalid': 'Line {line}: {reason}',
  'issues.mojibake': 'Line {line}, {column}: {kind}',
  'error.title': 'Could not read the file',
  'error.server': 'Hoppin is not answering. Is `hoppin serve` still running?',
  'lang': 'Language',
};

type Key = keyof typeof en;
type Dict = Record<Key, string>;

const ja: Dict = {
  'nav.inspect': 'ファイル確認',
  'drop.title': 'ファイルの読み取りを確認',
  'drop.body':
    'CSV や TSV をドロップすると、Hoppin が判定した文字コードと区切り文字、列の型、最初の 200 行を表示します。ファイルはこのコンピューターの外に送られません。',
  'drop.choose': 'ファイルを選択',
  'drop.release': '離すと読み取りを確認します',
  'drop.encodings': '対応文字コード',
  'drop.excel': 'Excel ファイルはバージョン 0.2.0 から読み込めます。今は CSV で保存してください。',
  'loading': '読み取り中',
  'result.another': '別のファイル',
  'result.period': '期間 {period}',
  'result.size': '{size}',
  'result.readIn': '{ms} ms で読み取り',
  'stamp.label': '読み取り',
  'conf.high': '確実',
  'conf.medium': 'ほぼ確実',
  'conf.low': '要確認',
  'reason.specified': '指定どおり',
  'reason.byte order mark': '先頭の BOM から判定',
  'reason.ASCII only': 'ASCII 文字のみ',
  'reason.valid UTF-8': '全体が正しい UTF-8',
  'reason.UTF-16 byte pattern': 'UTF-16 のバイト配置から判定',
  'reason.only encoding without invalid bytes': '不正なバイトなしで読める唯一の文字コード',
  'reason.character statistics': '文字の出現傾向から判定',
  'reason.fewest invalid bytes (file may be damaged)': '不正なバイトが最も少ない文字コード。ファイルが壊れている可能性があります',
  'alternatives': '{list} でも読めます',
  'stat.rows': '行数',
  'stat.invalid': '取り分けた行',
  'stat.mojibake': '文字化けの疑い',
  'stat.columns': '列数',
  'opt.title': '読み取り設定',
  'opt.encoding': '文字コード',
  'opt.delimiter': '区切り文字',
  'opt.auto': '自動判定',
  'opt.auto.value': '自動判定（{value}）',
  'delim.,': 'カンマ',
  'delim.\t': 'タブ',
  'delim.;': 'セミコロン',
  'delim.|': 'パイプ',
  'header.yes': '1 行目は見出し',
  'header.no': '見出し行なし',
  'preview.title': '先頭の行',
  'preview.count': '{total} 行中 {shown} 行',
  'preview.line': '行',
  'columns.title': '列',
  'columns.name': '列名',
  'columns.type': '型',
  'columns.empty': '空',
  'columns.maxlen': '最長',
  'columns.precision': 'NUMBER({p}, {s})',
  'type.empty': '空',
  'type.boolean': '真偽値',
  'type.integer': '整数',
  'type.decimal': '小数',
  'type.date': '日付',
  'type.timestamp': '日時',
  'type.string': '文字列',
  'issues.title': '確認すること',
  'issues.none': '確認することはありません。すべての行の項目数がそろっています。',
  'issues.lowconf': '文字コードの判定が確実ではありません。文字が正しく見えない場合は、読み取り設定で文字コードを選んでください。',
  'issues.invalid': '{line} 行目：{reason}',
  'issues.mojibake': '{line} 行目「{column}」：{kind}',
  'error.title': 'ファイルを読み取れませんでした',
  'error.server': 'Hoppin から応答がありません。`hoppin serve` が動いているか確認してください。',
  'lang': '表示言語',
};

const zhHans: Dict = {
  'nav.inspect': '检查文件',
  'drop.title': '检查 Hoppin 如何读取文件',
  'drop.body':
    '拖入 CSV 或 TSV 文件，即可查看 Hoppin 识别出的字符编码、分隔符、列类型和前 200 行。文件不会离开这台电脑。',
  'drop.choose': '选择文件',
  'drop.release': '松开即可检查此文件',
  'drop.encodings': '支持的编码',
  'drop.excel': 'Excel 文件将从 0.2.0 版起支持读取。目前请先另存为 CSV。',
  'loading': '正在读取',
  'result.another': '换一个文件',
  'result.period': '期间 {period}',
  'result.size': '{size}',
  'result.readIn': '读取用时 {ms} ms',
  'stamp.label': '读取为',
  'conf.high': '确定',
  'conf.medium': '较可能',
  'conf.low': '需确认',
  'reason.specified': '按指定',
  'reason.byte order mark': '根据开头的 BOM',
  'reason.ASCII only': '仅含 ASCII 字符',
  'reason.valid UTF-8': '全部为有效 UTF-8',
  'reason.UTF-16 byte pattern': '根据 UTF-16 字节排列',
  'reason.only encoding without invalid bytes': '唯一不含无效字节的编码',
  'reason.character statistics': '根据字符统计判断',
  'reason.fewest invalid bytes (file may be damaged)': '无效字节最少的编码。文件可能已损坏',
  'alternatives': '也可按 {list} 读取',
  'stat.rows': '行数',
  'stat.invalid': '单独存放的行',
  'stat.mojibake': '疑似乱码',
  'stat.columns': '列数',
  'opt.title': '读取设置',
  'opt.encoding': '字符编码',
  'opt.delimiter': '分隔符',
  'opt.auto': '自动识别',
  'opt.auto.value': '自动识别（{value}）',
  'delim.,': '逗号',
  'delim.\t': '制表符',
  'delim.;': '分号',
  'delim.|': '竖线',
  'header.yes': '第 1 行是标题行',
  'header.no': '没有标题行',
  'preview.title': '前几行',
  'preview.count': '共 {total} 行，显示 {shown} 行',
  'preview.line': '行',
  'columns.title': '列',
  'columns.name': '列名',
  'columns.type': '类型',
  'columns.empty': '空值',
  'columns.maxlen': '最长',
  'columns.precision': 'NUMBER({p}, {s})',
  'type.empty': '空',
  'type.boolean': '布尔',
  'type.integer': '整数',
  'type.decimal': '小数',
  'type.date': '日期',
  'type.timestamp': '日期时间',
  'type.string': '文本',
  'issues.title': '需要检查',
  'issues.none': '没有需要检查的内容。每一行的字段数都一致。',
  'issues.lowconf': '字符编码的判断不确定。如果文字显示不正确，请在读取设置中选择编码。',
  'issues.invalid': '第 {line} 行：{reason}',
  'issues.mojibake': '第 {line} 行“{column}”：{kind}',
  'error.title': '无法读取文件',
  'error.server': 'Hoppin 没有响应。请确认 `hoppin serve` 仍在运行。',
  'lang': '界面语言',
};

const zhHant: Dict = {
  'nav.inspect': '檢查檔案',
  'drop.title': '檢查 Hoppin 如何讀取檔案',
  'drop.body':
    '拖入 CSV 或 TSV 檔案，即可查看 Hoppin 判斷出的字元編碼、分隔符號、欄位型別和前 200 列。檔案不會離開這台電腦。',
  'drop.choose': '選擇檔案',
  'drop.release': '放開即可檢查此檔案',
  'drop.encodings': '支援的編碼',
  'drop.excel': 'Excel 檔案將從 0.2.0 版起支援讀取。目前請先另存為 CSV。',
  'loading': '正在讀取',
  'result.another': '換一個檔案',
  'result.period': '期間 {period}',
  'result.size': '{size}',
  'result.readIn': '讀取耗時 {ms} ms',
  'stamp.label': '讀取為',
  'conf.high': '確定',
  'conf.medium': '大致確定',
  'conf.low': '需確認',
  'reason.specified': '依指定',
  'reason.byte order mark': '依開頭的 BOM 判斷',
  'reason.ASCII only': '只含 ASCII 字元',
  'reason.valid UTF-8': '全部為有效的 UTF-8',
  'reason.UTF-16 byte pattern': '依 UTF-16 位元組排列判斷',
  'reason.only encoding without invalid bytes': '唯一不含無效位元組的編碼',
  'reason.character statistics': '依字元統計判斷',
  'reason.fewest invalid bytes (file may be damaged)': '無效位元組最少的編碼。檔案可能已損壞',
  'alternatives': '也可用 {list} 讀取',
  'stat.rows': '列數',
  'stat.invalid': '另外存放的列',
  'stat.mojibake': '疑似亂碼',
  'stat.columns': '欄數',
  'opt.title': '讀取設定',
  'opt.encoding': '字元編碼',
  'opt.delimiter': '分隔符號',
  'opt.auto': '自動判斷',
  'opt.auto.value': '自動判斷（{value}）',
  'delim.,': '逗號',
  'delim.\t': 'Tab',
  'delim.;': '分號',
  'delim.|': '直線',
  'header.yes': '第 1 列是標題列',
  'header.no': '沒有標題列',
  'preview.title': '前幾列',
  'preview.count': '共 {total} 列，顯示 {shown} 列',
  'preview.line': '列',
  'columns.title': '欄位',
  'columns.name': '欄位名稱',
  'columns.type': '型別',
  'columns.empty': '空值',
  'columns.maxlen': '最長',
  'columns.precision': 'NUMBER({p}, {s})',
  'type.empty': '空',
  'type.boolean': '布林',
  'type.integer': '整數',
  'type.decimal': '小數',
  'type.date': '日期',
  'type.timestamp': '日期時間',
  'type.string': '文字',
  'issues.title': '需要檢查',
  'issues.none': '沒有需要檢查的項目。每一列的欄位數都一致。',
  'issues.lowconf': '字元編碼的判斷不確定。如果文字顯示不正確，請在讀取設定中選擇編碼。',
  'issues.invalid': '第 {line} 列：{reason}',
  'issues.mojibake': '第 {line} 列「{column}」：{kind}',
  'error.title': '無法讀取檔案',
  'error.server': 'Hoppin 沒有回應。請確認 `hoppin serve` 仍在執行。',
  'lang': '介面語言',
};

const ko: Dict = {
  'nav.inspect': '파일 확인',
  'drop.title': 'Hoppin이 파일을 어떻게 읽는지 확인',
  'drop.body':
    'CSV나 TSV 파일을 끌어다 놓으면 Hoppin이 판단한 문자 인코딩과 구분자, 열 형식, 처음 200행을 보여 줍니다. 파일은 이 컴퓨터 밖으로 전송되지 않습니다.',
  'drop.choose': '파일 선택',
  'drop.release': '놓으면 이 파일을 확인합니다',
  'drop.encodings': '지원 인코딩',
  'drop.excel': 'Excel 파일은 0.2.0 버전부터 읽을 수 있습니다. 지금은 CSV로 저장해 주세요.',
  'loading': '읽는 중',
  'result.another': '다른 파일',
  'result.period': '기간 {period}',
  'result.size': '{size}',
  'result.readIn': '{ms} ms 만에 읽음',
  'stamp.label': '읽은 방식',
  'conf.high': '확실',
  'conf.medium': '거의 확실',
  'conf.low': '확인 필요',
  'reason.specified': '지정한 대로',
  'reason.byte order mark': '파일 앞의 BOM으로 판단',
  'reason.ASCII only': 'ASCII 문자만 있음',
  'reason.valid UTF-8': '전체가 올바른 UTF-8',
  'reason.UTF-16 byte pattern': 'UTF-16 바이트 배치로 판단',
  'reason.only encoding without invalid bytes': '잘못된 바이트 없이 읽히는 유일한 인코딩',
  'reason.character statistics': '문자 통계로 판단',
  'reason.fewest invalid bytes (file may be damaged)': '잘못된 바이트가 가장 적은 인코딩. 파일이 손상되었을 수 있습니다',
  'alternatives': '{list}(으)로도 읽을 수 있습니다',
  'stat.rows': '행 수',
  'stat.invalid': '따로 둔 행',
  'stat.mojibake': '깨진 문자 의심',
  'stat.columns': '열 수',
  'opt.title': '읽기 설정',
  'opt.encoding': '문자 인코딩',
  'opt.delimiter': '구분자',
  'opt.auto': '자동 판단',
  'opt.auto.value': '자동 판단 ({value})',
  'delim.,': '쉼표',
  'delim.\t': '탭',
  'delim.;': '세미콜론',
  'delim.|': '파이프',
  'header.yes': '1행은 머리글',
  'header.no': '머리글 행 없음',
  'preview.title': '처음 행',
  'preview.count': '{total}행 중 {shown}행',
  'preview.line': '행',
  'columns.title': '열',
  'columns.name': '열 이름',
  'columns.type': '형식',
  'columns.empty': '빈 값',
  'columns.maxlen': '최대 길이',
  'columns.precision': 'NUMBER({p}, {s})',
  'type.empty': '빈 열',
  'type.boolean': '논리값',
  'type.integer': '정수',
  'type.decimal': '소수',
  'type.date': '날짜',
  'type.timestamp': '날짜 시간',
  'type.string': '텍스트',
  'issues.title': '확인할 항목',
  'issues.none': '확인할 항목이 없습니다. 모든 행의 필드 수가 같습니다.',
  'issues.lowconf': '문자 인코딩 판단이 확실하지 않습니다. 글자가 올바르게 보이지 않으면 읽기 설정에서 인코딩을 선택해 주세요.',
  'issues.invalid': '{line}행: {reason}',
  'issues.mojibake': '{line}행 "{column}": {kind}',
  'error.title': '파일을 읽지 못했습니다',
  'error.server': 'Hoppin이 응답하지 않습니다. `hoppin serve`가 실행 중인지 확인해 주세요.',
  'lang': '표시 언어',
};

const DICTS: Record<Locale, Dict> = { en, ja, 'zh-Hans': zhHans, 'zh-Hant': zhHant, ko };

const STORAGE_KEY = 'hoppin.locale';

/** Picks the saved locale, else the browser's, else Japanese. */
export function initialLocale(): Locale {
  const saved = typeof localStorage !== 'undefined' ? localStorage.getItem(STORAGE_KEY) : null;
  if (saved && (LOCALES as readonly string[]).includes(saved)) return saved as Locale;
  const langs = typeof navigator !== 'undefined' ? navigator.languages ?? [navigator.language] : [];
  for (const l of langs) {
    const tag = l.toLowerCase();
    if (tag.startsWith('ja')) return 'ja';
    if (tag.startsWith('ko')) return 'ko';
    if (tag === 'zh-tw' || tag === 'zh-hk' || tag === 'zh-mo' || tag.startsWith('zh-hant')) return 'zh-Hant';
    if (tag.startsWith('zh')) return 'zh-Hans';
    if (tag.startsWith('en')) return 'en';
  }
  return 'ja';
}

class I18n {
  locale = $state<Locale>(initialLocale());

  set(l: Locale) {
    this.locale = l;
    try {
      localStorage.setItem(STORAGE_KEY, l);
    } catch {
      // Private mode: the choice lasts for this page only.
    }
  }

  /** Translates `key`, filling `{name}` placeholders. Unknown keys fall back to English, then to the key. */
  t = (key: string, params: Record<string, string | number> = {}): string => {
    const dict = DICTS[this.locale] as Record<string, string>;
    const s = dict[key] ?? (en as Record<string, string>)[key] ?? key;
    return s.replace(/\{(\w+)\}/g, (m, k: string) => (k in params ? String(params[k]) : m));
  };

  /** Whether `key` exists, for messages from the server that may or may not be known. */
  has(key: string): boolean {
    return key in en;
  }

  number(n: number): string {
    return new Intl.NumberFormat(this.locale).format(n);
  }
}

export const i18n = new I18n();

// Keep every dictionary complete: a missing key fails `npm run check`.
export const _complete: Record<Locale, Dict> = DICTS;
