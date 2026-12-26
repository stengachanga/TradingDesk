/**
 * Typed widget registry (V2-2). Pure data, no React imports, so it can be
 * unit-tested with `node --test`.
 */

export const WIDGET_IDS = [
  "W-watch",
  "W-search",
  "W-card",
  "W-chart",
  "W-ticket",
  "W-blotter",
  "W-portfolio",
  "W-connections",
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
  "W-ticket": {
    id: "W-ticket",
    title: "Заявка",
    description: "Лимитная заявка: проверка, затем «Выставить»",
    symbolAware: true,
    allowMultiple: true,
    minWidth: 260,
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
  "W-connections": {
    id: "W-connections",
    title: "Подключения",
    description: "Подключения брокеров, токены в хранилище секретов, live по подключению",
    symbolAware: false,
    allowMultiple: true,
    minWidth: 320,
    minHeight: 160,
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
