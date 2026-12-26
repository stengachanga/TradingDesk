# multi-monitor-windows Specification

## Purpose

Нативные окна на нескольких мониторах, window-layout.json, общий хаб котировок и синхронизация цветовых каналов между окнами (V2-4).

## Requirements

### Requirement: Window layout is persisted and restored safely

Приложение SHALL хранить главное и дополнительные окна в `window-layout.json` с `schemaVersion: 1`. Запись SHALL быть атомарной (временный файл и rename) с резервной копией. Битый файл или неизвестная версия SHALL давать раскладку по умолчанию без удаления файла.

#### Scenario: Corrupt layout file

- **WHEN** `window-layout.json` содержит некорректный JSON
- **THEN** загружается раскладка по умолчанию, а файл не изменяется

### Requirement: Windows from disconnected monitors return to the primary monitor

Если сохранённый монитор окна отключён или полоса заголовка окна не видна ни на одном подключённом мониторе, окно SHALL открываться в видимой области основного монитора.

#### Scenario: Second monitor disconnected

- **WHEN** окно `desk-win-1` сохранено на мониторе `second`, а при запуске доступен только основной монитор
- **THEN** окно размещается в видимой области основного монитора

### Requirement: Secondary windows are native Tauri windows

Команда выноса SHALL создавать нативное окно через `WebviewWindowBuilder` с меткой `desk-win-*`. UI SHALL NOT использовать `window.open` или браузерный pop-out. В браузерном режиме команда SHALL показывать пояснение.

#### Scenario: Detach in browser preview

- **WHEN** пользователь нажимает «Новое окно» в браузере без Tauri
- **THEN** показывается пояснение, новое браузерное окно не открывается

### Requirement: All windows share one quote hub

Все окна SHALL получать котировки от одного хаба бэкенда. Число upstream-потоков к брокеру SHALL NOT расти с числом окон. Очереди подписчиков SHALL быть ограничены; при переполнении SHALL отбрасываться промежуточные котировки, но не события заявок и ошибок.

#### Scenario: Three windows

- **WHEN** открыты главное окно и два окна `desk-win-*`
- **THEN** `GET /api/quote-hub` показывает три подписчика и один upstream-поток

### Requirement: Colour link channels synchronize across windows

Смена инструмента цветового канала в одном окне SHALL обновлять панели того же канала в других окнах. Окно SHALL игнорировать собственное эхо, чтобы не возникало петли.

#### Scenario: Linked chart on another monitor

- **WHEN** в главном окне выбран GAZP в панели синего канала
- **THEN** вынесенный график синего канала в `desk-win-1` показывает GAZP
