# plugin-slot Specification

## Purpose

Каркас локального плагина (P2-5, `W-plugin`): модуль регистрирует панель через API терминала. Сеть и брокер недоступны, только engine. Магазина нет.

## Requirements

### Requirement: Empty slot until a module is loaded

Виджет `W-plugin` (`PluginSlot`) SHALL показывать пустое место и текст «Модуль не загружен», пока ни один модуль не вызвал `registerPlugin`. Реестр рабочих столов SHALL содержать `W-plugin` с русским заголовком «Плагин».

#### Scenario: Fresh slot

- **WHEN** панель `W-plugin` открыта и реестр плагинов пуст
- **THEN** слот показывает «Модуль не загружен» и не рисует панель модуля

### Requirement: Loaded module shows its name

После `registerPlugin` слот SHALL показать `title` модуля. Выгрузка (`unregisterPlugin`) SHALL вернуть пустое состояние.

#### Scenario: Load local example

- **WHEN** пользователь загружает локальный пример
- **THEN** слот показывает имя модуля и панель, которую модуль смонтировал через API

### Requirement: Plugin context is engine-only

Контекст, который терминал передаёт в `mount`, SHALL содержать только версию API и снимок engine (`ticker`, `venue`, `name`, `last`). Поля брокера, токена, `fetch`, `place` и `liveTrading` SHALL отсутствовать. Магазина модулей нет.

#### Scenario: Context has no broker surface

- **WHEN** модуль получает `PluginContext`
- **THEN** в контексте нет методов сети и заявок, только frozen engine snapshot
