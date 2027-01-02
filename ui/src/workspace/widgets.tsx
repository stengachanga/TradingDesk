import { useEffect, useState, type ReactNode } from "react";
import type { IDockviewPanelProps } from "dockview-react";
import { Blotter } from "@/components/Blotter";
import { TradeJournal } from "@/components/TradeJournal";
import { BrokerPicker } from "@/components/BrokerPicker";
import { Connections } from "@/components/Connections";
import { Allocation } from "@/components/analytics/Allocation";
import { AnalyticsSummary } from "@/components/analytics/AnalyticsSummary";
import { EquityCurve } from "@/components/analytics/EquityCurve";
import { PnlAttribution } from "@/components/analytics/PnlAttribution";
import { Risk } from "@/components/analytics/Risk";
import { ChartPane, type ChartInterval } from "@/components/ChartPane";
import { InstrumentCard } from "@/components/InstrumentCard";
import { InstrumentSearch } from "@/components/InstrumentSearch";
import { HotkeySheet } from "@/components/HotkeySheet";
import { IndicatorLegend } from "@/components/IndicatorLegend";
import { PluginSlot } from "@/components/PluginSlot";
import { DomLadder } from "@/components/DomLadder";
import { OrderTicket } from "@/components/OrderTicket";
import { TimeAndSales } from "@/components/TimeAndSales";
import { Portfolio } from "@/components/Portfolio";
import { RobotList } from "@/components/RobotList";
import { RobotConfig } from "@/components/RobotConfig";
import { KillSwitch } from "@/components/KillSwitch";
import { RobotLog } from "@/components/RobotLog";
import { Backtest } from "@/components/Backtest";
import { Watchlist } from "@/components/Watchlist";
import { quoteKey } from "@/lib/quotes";
import type { WatchlistRow } from "@/lib/watchlist";
import { isInstrumentRef, isLinkChannel, resolveInstrument, type LinkChannel } from "./linking";
import { isChartInterval } from "./registry";
import { useWorkspace } from "./WorkspaceContext";

export type WidgetParams = {
  widget?: string;
  link?: LinkChannel;
  interval?: ChartInterval;
  instrument?: WatchlistRow;
  /** Reserved for V2-3: account context per widget (`accountKey`). */
  accountContext?: string | null;
};

export function panelLink(params: WidgetParams | undefined): LinkChannel {
  return params && isLinkChannel(params.link) ? params.link : "none";
}

/** Re-render when dockview panel parameters change (link channel, interval). */
function usePanelParams(props: IDockviewPanelProps<WidgetParams>): WidgetParams {
  const [params, setParams] = useState<WidgetParams>(props.params ?? {});
  useEffect(() => {
    const disposable = props.api.onDidParametersChange((next) => {
      setParams((prev) => ({ ...prev, ...(next as WidgetParams) }));
    });
    return () => disposable.dispose();
  }, [props.api]);
  return params;
}

function usePanelInstrument(
  props: IDockviewPanelProps<WidgetParams>,
  params: WidgetParams,
): { instrument: WatchlistRow; link: LinkChannel } {
  const ws = useWorkspace();
  const link = panelLink(params);
  const fallback = isInstrumentRef(params.instrument)
    ? params.instrument
    : ws.defaultInstrument;
  const instrument = resolveInstrument(
    ws.links,
    { panelId: props.api.id, link },
    fallback,
  );
  return { instrument, link };
}

function Frame({ children, scroll }: { children: ReactNode; scroll?: boolean }) {
  return (
    <div
      className={
        scroll
          ? "flex h-full min-h-0 flex-col overflow-auto bg-[var(--color-bg)]"
          : "flex h-full min-h-0 flex-col overflow-hidden bg-[var(--color-bg)]"
      }
    >
      {children}
    </div>
  );
}

export function WatchWidget(props: IDockviewPanelProps<WidgetParams>) {
  const ws = useWorkspace();
  const params = usePanelParams(props);
  const { instrument, link } = usePanelInstrument(props, params);
  return (
    <Frame>
      <Watchlist
        rows={ws.rows}
        quotes={ws.quotes}
        feed={ws.feed}
        feedError={ws.feedError}
        selected={instrument}
        showSearch={false}
        onSelect={(row) => ws.select(props.api.id, link, row)}
        onAddAndSelect={(row) => ws.addAndSelect(props.api.id, link, row)}
      />
    </Frame>
  );
}

export function SearchWidget(props: IDockviewPanelProps<WidgetParams>) {
  const ws = useWorkspace();
  const params = usePanelParams(props);
  const { link } = usePanelInstrument(props, params);
  return (
    <Frame scroll>
      <InstrumentSearch
        onAddAndSelect={(row) => ws.addAndSelect(props.api.id, link, row)}
      />
    </Frame>
  );
}

export function CardWidget(props: IDockviewPanelProps<WidgetParams>) {
  const params = usePanelParams(props);
  const { instrument } = usePanelInstrument(props, params);
  return (
    <Frame scroll>
      <div className="flex h-7 shrink-0 items-center border-b border-[var(--color-line)] bg-[var(--color-panel)] px-3 font-mono text-[11px]">
        {instrument.ticker} · {instrument.venue}
      </div>
      <InstrumentCard ticker={instrument.ticker} venue={instrument.venue} />
    </Frame>
  );
}

export function ChartWidget(props: IDockviewPanelProps<WidgetParams>) {
  const ws = useWorkspace();
  const params = usePanelParams(props);
  const { instrument } = usePanelInstrument(props, params);
  const interval: ChartInterval = isChartInterval(params.interval)
    ? params.interval
    : "D";
  const quote = ws.quotes.get(quoteKey(instrument.ticker, instrument.venue));
  return (
    <Frame>
      <ChartPane
        instrument={instrument}
        quote={quote}
        liveTrading={ws.liveTrading}
        onOrderPlaced={ws.bumpOrders}
        interval={interval}
        onIntervalChange={(next) => props.api.updateParameters({ interval: next })}
        showCard={false}
        showTicket={false}
      />
    </Frame>
  );
}

export function IndicatorsWidget() {
  return (
    <Frame>
      <div className="flex h-7 shrink-0 items-center border-b border-[var(--color-line)] bg-[var(--color-panel)] px-3 text-[11px] font-semibold uppercase tracking-[0.14em] text-[var(--color-muted)]">
        Индикаторы
      </div>
      <div className="px-3 py-2">
        <IndicatorLegend />
        <p className="mt-2 text-[11px] leading-snug text-[var(--color-muted)]">
          SMA рисуется на свечах, RSI — отдельной шкалой. Считается TA-Lib
          (BSD), не своей формулой. Период общий для всех графиков окна.
        </p>
      </div>
    </Frame>
  );
}

export function PluginWidget(props: IDockviewPanelProps<WidgetParams>) {
  const ws = useWorkspace();
  const params = usePanelParams(props);
  const { instrument } = usePanelInstrument(props, params);
  const quote = ws.quotes.get(quoteKey(instrument.ticker, instrument.venue));
  return (
    <Frame>
      <PluginSlot instrument={instrument} quote={quote} />
    </Frame>
  );
}

export function TicketWidget(props: IDockviewPanelProps<WidgetParams>) {
  const ws = useWorkspace();
  const params = usePanelParams(props);
  const { instrument } = usePanelInstrument(props, params);
  const quote = ws.quotes.get(quoteKey(instrument.ticker, instrument.venue));
  return (
    <Frame scroll>
      <div className="flex h-7 shrink-0 items-center justify-between border-b border-[var(--color-line)] bg-[var(--color-panel)] px-3 text-[11px]">
        <span className="font-semibold uppercase tracking-[0.14em] text-[var(--color-muted)]">
          Заявка
        </span>
        <span className="font-mono">
          {instrument.ticker} · {instrument.venue} · Sandbox
        </span>
      </div>
      <OrderTicket
        ticker={instrument.ticker}
        venue={instrument.venue}
        quote={quote}
        liveTrading={ws.liveTrading}
        onOrderPlaced={ws.bumpOrders}
        priceHint={
          ws.ticketPriceHint?.ticker === instrument.ticker
            ? ws.ticketPriceHint
            : null
        }
        qtyHint={
          ws.ticketQtyHint?.ticker === instrument.ticker
            ? ws.ticketQtyHint
            : null
        }
      />
    </Frame>
  );
}

export function DomWidget(props: IDockviewPanelProps<WidgetParams>) {
  const params = usePanelParams(props);
  const { instrument } = usePanelInstrument(props, params);
  return (
    <Frame>
      <DomLadder ticker={instrument.ticker} venue={instrument.venue} />
    </Frame>
  );
}

export function TapeWidget(props: IDockviewPanelProps<WidgetParams>) {
  const params = usePanelParams(props);
  const { instrument } = usePanelInstrument(props, params);
  return (
    <Frame>
      <TimeAndSales ticker={instrument.ticker} venue={instrument.venue} />
    </Frame>
  );
}

export function HotkeysWidget() {
  return (
    <Frame>
      <HotkeySheet />
    </Frame>
  );
}

export function BlotterWidget() {
  const ws = useWorkspace();
  return (
    <Frame>
      <Blotter
        liveTrading={ws.liveTrading}
        feed={ws.feed}
        refreshNonce={ws.ordersRefresh}
      />
    </Frame>
  );
}

export function PortfolioWidget() {
  const ws = useWorkspace();
  return (
    <Frame>
      <Portfolio feed={ws.feed} refreshNonce={ws.ordersRefresh} onOrderPlaced={ws.bumpOrders} />
    </Frame>
  );
}

export function ConnectionsWidget() {
  return (
    <Frame>
      <Connections />
    </Frame>
  );
}

export function AnalyticsSummaryWidget() {
  return (
    <Frame>
      <AnalyticsSummary />
    </Frame>
  );
}

export function AllocationWidget() {
  return (
    <Frame>
      <Allocation />
    </Frame>
  );
}

export function EquityCurveWidget() {
  return (
    <Frame>
      <EquityCurve />
    </Frame>
  );
}

export function PnlAttributionWidget() {
  return (
    <Frame>
      <PnlAttribution />
    </Frame>
  );
}

export function RiskWidget() {
  return (
    <Frame>
      <Risk />
    </Frame>
  );
}

export function RobotsWidget() {
  return (
    <Frame scroll>
      <RobotList />
    </Frame>
  );
}

export function RobotConfigWidget() {
  return (
    <Frame scroll>
      <RobotConfig />
    </Frame>
  );
}

export function KillWidget() {
  return (
    <Frame>
      <KillSwitch />
    </Frame>
  );
}

export function BrokerWidget() {
  return (
    <Frame scroll>
      <BrokerPicker />
    </Frame>
  );
}

export function RobotLogWidget() {
  return (
    <Frame scroll>
      <RobotLog />
    </Frame>
  );
}

export function TradeJournalWidget() {
  const ws = useWorkspace();
  return (
    <Frame>
      <TradeJournal feed={ws.feed} refreshNonce={ws.ordersRefresh} />
    </Frame>
  );
}

export function BacktestWidget(props: IDockviewPanelProps<WidgetParams>) {
  const params = usePanelParams(props);
  const { instrument } = usePanelInstrument(props, params);
  return (
    <Frame>
      <Backtest ticker={instrument.ticker} venue={instrument.venue} />
    </Frame>
  );
}
