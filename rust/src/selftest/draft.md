---
title: 自己診断用の原稿
author: Octavo
date: 2026-01-01
---

## 要旨

引用が組めているかを見るための短い要旨。@smith2003 を1つだけ引く。

## はじめに {#sec-intro}

地の文の引用は @yamada2020 のように書く。括弧に入れるなら
[@smith2003; @exampleorg2011] とする。所有格は \poscite{smith2003}の議論、
日本語なら\poscite{yamada2020}の指摘、のように書く。

相互参照はラベルで書く: @sec-analysis、@tbl-desc、@fig-trend、@eq-model。

::: notes
発表者ノート。typst-slides では落ち、typst-notes では台本に残る。
:::

分析が出した数値は {{n_obs}} 件、係数 {{coef_x}}（*p* {{p_x}}）のように
差し込まれる（assets/values/selftest.json から）。

## 分析 {#sec-analysis}

| 変数 | 平均 | 標準偏差 |
|---|---|---|
| x | 1.2 | 0.3 |
| y | 3.4 | 0.8 |

: 記述統計 {#tbl-desc}

*注: 架空の数値。*

$$
y_i = \beta_0 + \beta_1 x_i
$$ {#eq-model}

![推移](assets/figures/trend.png){#fig-trend}

## 参考文献
