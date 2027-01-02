/**
 * Typed widget registry (V2-2). Pure data, no React imports, so it can be
 * unit-tested with `node --test`.
 */

export const WIDGET_IDS = [
  "W-watch",
  "W-search",
  "W-card",
  "W-chart",
  "W-indicators",
  "W-plugin",
  "W-ticket",
  "W-dom",
  "W-tape",
  "W-hotkeys",
  "W-blotter",
  "W-trade-journal",
  "W-portfolio",
  "W-connections",
  "W-broker",
  "W-analytics-summary",
  "W-allocation",
  "W-equity-curve",
  "W-pnl-attribution",
  "W-risk",
  "W-robots",
  "W-robot-config",
  "W-kill",
  "W-robot-log",
  "W-backtest",
] as const;

export type WidgetId = (typeof WIDGET_IDS)[number];

export type WidgetMeta = {
  id: WidgetId;
  /** Russian title shown in the tab and in the «+ Виджет» menu. */
  title: string;
  description: string;
  /** Whether the widget follows a symbol link channel. */
  symbolAware: boolean;
  /** Several instances of the same widget may be open at once. */
  allowMultiple: boolean;
  minWidth: number;
  minHeight: number;
};

export const WIDGET_REGISTRY: Record<WidgetId, WidgetMeta> = {
  "W-watch": {
    id: "W-watch",
    title: "Котировки",
    description: "Вочлист: bid/ask по ticker · venue",
    symbolAware: true,
    allowMultiple: true,
    minWidth: 200,
    minHeight: 120,
  },
  "W-search": {
    id: "W-search",
    title: "Поиск инструментов",
    description: "Поиск по тикеру, названию или ISIN",
    symbolAware: true,
    allowMultiple: true,
    minWidth: 200,
    minHeight: 80,
  },
  "W-card": {
    id: "W-card",
    title: "Карточка инструмента",
    description: "Лот, шаг цены, валюта, ISIN, торговый статус",
    symbolAware: true,
    allowMultiple: true,
    minWidth: 200,
    minHeight: 40,
  },
  "W-chart": {
    id: "W-chart",
    title: "График",
    description: "Свечи; несколько графиков разных тикеров и интервалов",
    symbolAware: true,
    allowMultiple: true,
    minWidth: 240,
    minHeight: 160,
  },
  "W-indicators": {
    id: "W-indicators",
    title: "Индикаторы",
    description: "SMA и RSI через TA-Lib: вкл/выкл и период",
    symbolAware: false,
    allowMultiple: true,
    minWidth: 220,
    minHeight: 80,
  },
  "W-plugin": {
    id: "W-plugin",
    title: "Плагин",
    description: "Слот локального модуля: пусто, пока не загружен; имя модуля, если загружен",
    symbolAware: true,
    allowMultiple: true,
    minWidth: 220,
    minHeight: 80,
  },
  "W-ticket": {
    id: "W-ticket",
    title: "Заявка",
    description: "Лимитная заявка: проверка, затем «Выставить»",
    symbolAware: true,
    allowMultiple: true,
    minWidth: 260,
    minHeight: 120,
  },
  "W-dom": {
    id: "W-dom",
    title: "Стакан",
    description: "Лестница bid/ask из get_orderbook; клик подставляет цену в тикет",
    symbolAware: true,
    allowMultiple: true,
    minWidth: 220,
    minHeight: 160,
  },
  "W-tape": {
    id: "W-tape",
    title: "Лента сделок",
    description: "Обезличенные сделки из потока market data (до 500 строк)",
    symbolAware: true,
    allowMultiple: true,
    minWidth: 220,
    minHeight: 140,
  },
  "W-hotkeys": {
    id: "W-hotkeys",
    title: "Горячие клавиши",
    description: "Таблица сочетаний тикета; системные клавиши не захватываются",
    symbolAware: false,
    allowMultiple: true,
    minWidth: 280,
    minHeight: 120,
  },
  "W-blotter": {
    id: "W-blotter",
    title: "Заявки",
    description: "Блоттер заявок песочницы и отмена",
    symbolAware: false,
    allowMultiple: true,
    minWidth: 260,
    minHeight: 120,
  },
  "W-trade-journal": {
    id: "W-trade-journal",
    title: "Журнал сделок",
    description: "Исполненные сделки по счетам с фильтрами и реализованным P&L (FIFO)",
    symbolAware: false,
    allowMultiple: true,
    minWidth: 320,
    minHeight: 160,
  },
  "W-connections": {
    id: "W-connections",
    title: "Подключения",
    description: "Подключения брокеров, токены в хранилище секретов, live по подключению",
    symbolAware: false,
    allowMultiple: true,
    minWidth: 320,
    minHeight: 160,
  },
  "W-broker": {
    id: "W-broker",
    title: "Брокеры",
    description: "Список адаптеров; недоступный на этой ОС не выбирается",
    symbolAware: false,
    allowMultiple: true,
    minWidth: 240,
    minHeight: 120,
  },
  "W-analytics-summary": {
    id: "W-analytics-summary",
    title: "Сводка аналитики",
    description: "Стоимость, TWR, MWR, P&L и потоки за период",
    symbolAware: false,
    allowMultiple: true,
    minWidth: 260,
    minHeight: 140,
  },
  "W-allocation": {
    id: "W-allocation",
    title: "Аллокация",
    description: "Структура портфеля по классу, сектору, валюте, тикеру, счёту и брокеру",
    symbolAware: false,
    allowMultiple: true,
    minWidth: 260,
    minHeight: 140,
  },
  "W-equity-curve": {
    id: "W-equity-curve",
    title: "Кривая капитала",
    description: "NAV или индекс TWR и просадка за период",
    symbolAware: false,
    allowMultiple: true,
    minWidth: 280,
    minHeight: 160,
  },
  "W-pnl-attribution": {
    id: "W-pnl-attribution",
    title: "Атрибуция P&L",
    description: "Реализованный и нереализованный P&L, дивиденды, купоны, комиссии и налоги",
    symbolAware: false,
    allowMultiple: true,
    minWidth: 260,
    minHeight: 140,
  },
  "W-risk": {
    id: "W-risk",
    title: "Риск",
    description: "Волатильность, Шарп, Сортино и детали просадки",
    symbolAware: false,
    allowMultiple: true,
    minWidth: 240,
    minHeight: 140,
  },
  "W-portfolio": {
    id: "W-portfolio",
    title: "Портфель",
    description: "Счета, остатки и позиции",
    symbolAware: false,
    allowMultiple: true,
    minWidth: 260,
    minHeight: 120,
  },
  "W-robots": {
    id: "W-robots",
    title: "Роботы",
    description: "Имя, статус running/stopped и счёт процесса робота",
    symbolAware: false,
    allowMultiple: true,
    minWidth: 280,
    minHeight: 120,
  },
  "W-robot-config": {
    id: "W-robot-config",
    title: "Настройка робота",
    description: "Белый список, maxQtyLots, maxLoss и тумблер robotEnabled",
    symbolAware: false,
    allowMultiple: true,
    minWidth: 280,
    minHeight: 240,
  },
  "W-kill": {
    id: "W-kill",
    title: "Стоп роботов",
    description: "Одна кнопка останавливает всех роботов",
    symbolAware: false,
    allowMultiple: true,
    minWidth: 220,
    minHeight: 80,
  },
  "W-robot-log": {
    id: "W-robot-log",
    title: "Журнал робота",
    description: "Старт, проверка, заявка, отказ и остановка",
    symbolAware: false,
    allowMultiple: true,
    minWidth: 240,
    minHeight: 120,
  },
  "W-backtest": {
    id: "W-backtest",
    title: "Бэктест",
    description: "Проверка стратегий на исторических свечах (без реальных заявок)",
    symbolAware: true,
    allowMultiple: true,
    minWidth: 360,
    minHeight: 240,
  },
};

export const WIDGET_LIST: WidgetMeta[] = WIDGET_IDS.map(
  (id) => WIDGET_REGISTRY[id],
);

export function isWidgetId(value: unknown): value is WidgetId {
  return (
    typeof value === "string" && (WIDGET_IDS as readonly string[]).includes(value)
  );
}

export const CHART_INTERVALS = ["1m", "5m", "1h", "D"] as const;
export type ChartInterval = (typeof CHART_INTERVALS)[number];

export function isChartInterval(value: unknown): value is ChartInterval {
  return (
    typeof value === "string" &&
    (CHART_INTERVALS as readonly string[]).includes(value)
  );
}
