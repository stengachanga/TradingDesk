# Tasks

## 1. Контракт в человеческой спеке

- [x] 1.1 Дописать в `docs/spec-ru.md` правила из delta-specs `broker-sandbox`, `order-preview`, `venue-map` и `market-data`: хост песочницы, изоляция токена, виртуальный счёт и пополнение только RUB, снятие неисполненных заявок в конце сессии, preview без `PostOrder`, неизвестный `classCode` не становится `MOEX`, десятичная цена, поток котировки, отказ по квоте. Проверка: эти четыре поведения находятся поиском по `docs/spec-ru.md`.
- [x] 1.2 Добавить `.env.example` с именем переменной sandbox-токена и пустым значением. Проверка: `git grep` по репозиторию не находит сам токен, а пример файла есть.
- [x] 1.3 В README описать, где в Т-Инвестициях выпускается sandbox-токен и что боевой токен в MVP не подключается. Проверка: раздел читается без секрета и называет песочницу.

## 2. Проверка OpenSpec

- [x] 2.1 Прогнать `npx openspec validate --all --strict` и убедиться, что change `review-mvp-start` и три текущие спеки проходят.
- [x] 2.2 Сверить, что delta не меняет `instrument-identity`, `live-trading` и `terminal-shell`. Проверка: в `openspec/changes/review-mvp-start/specs` нет каталогов этих имён.

## Workflow follow-up

- После принятия change перенести требования в `openspec/specs` командой archive.
- Код `crates/adapter-tinvest` начинать отдельным change, когда задачи выше закрыты и sandbox-токен есть у владельца счёта вне git.
