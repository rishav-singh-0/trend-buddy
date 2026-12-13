# NSE cash-equity trading costs

Reviewed 13 December 2026. This comparison covers standard resident individual pricing.

| Charge | Zerodha | Groww |
| --- | --- | --- |
| Delivery brokerage | ₹0 for genuine delivery | 0.1% of executed order value, capped at ₹20, with a minimum of ₹5 or 2.5% of order value, whichever is lower |
| Intraday brokerage | 0.03% of executed order value, capped at ₹20 | Same as Groww delivery |
| Securities Transaction Tax (STT) | Delivery 0.1% on both sides. Intraday 0.025% on the sell side. | Same headline rates |
| Stamp duty | Delivery 0.015% on buys. Intraday 0.003% on buys. | Same headline rates |
| SEBI turnover charge | ₹10 per crore of turnover | Same headline rate |
| Depository participant (DP) charge | ₹15.34 or ₹15.05 including GST for a male or female primary holder, respectively. Normally charged once per stock per day when shares are debited from demat. | Pricing lists ₹16.50 plus ₹3.50 or ₹3.25 in depository fees, before GST, per delivery sell transaction. Groww waives its ₹16.50 component for a debit below ₹100. |
| GST | 18% on brokerage, exchange and SEBI charges, and separately on DP fees | 18% on brokerage, exchange, IPFT, SEBI and DP charges |

[Zerodha pricing](https://zerodha.com/charges/), [Zerodha DP rules](https://support.zerodha.com/category/account-opening/resident-individual/ri-charges/articles/what-do-dp-charges-mean), [Groww pricing](https://groww.in/pricing), [Groww brokerage minimum](https://groww.in/help/stocks/sx-reports/what-are-the-different-charges-mentioned-in-the-report)

## Classification and reconciliation

- Zerodha can apply intraday brokerage to a CNC order even if only part of its executed quantity is squared off intraday. It also documents intraday brokerage on a same-day sale and buyback of existing holdings. A replay must account for the full executed order value where this rule applies. For netted settlement, India’s STT rules use the stock's daily volume-weighted average price across purchases and sales, rounded to the nearest paise, to value the taxable shares. The collected tax is rounded to the nearest rupee. [Zerodha CNC brokerage examples](https://support.zerodha.com/category/account-opening/resident-individual/ri-charges/articles/brokerage-charged-for-partial-delivery), [Securities Transaction Tax Rules, rules 3 and 4](https://upload.indiacode.nic.in/showfile?actid=AC_CEN_2_11_00014_199215_1517807319932&filename=1492087548939.pdf&type=rule#page=2)
- Zerodha includes Investor Protection Fund Trust (IPFT) contributions in the exchange charge on its contract note. NSE shifted its cash-market split from ₹297 exchange and ₹10 IPFT to ₹306.99 exchange and ₹0.01 IPFT per crore per side on 1 March 2026. Both splits total ₹307 per crore. Groww's pricing page lists 0.00307% exchange plus 0.0001% IPFT, while its reports help lists 0.00297% exchange plus 0.0001% IPFT. The Groww preset uses the NSE circular’s combined rate and attributes the current IPFT component separately. Reconciliation against Groww’s dated contract notes is pending. [NSE circular](https://nsearchives.nseindia.com/content/circulars/FA73061.pdf), [Zerodha exchange charges](https://support.zerodha.com/category/account-opening/resident-individual/ri-charges/articles/exchange-transaction-charges), [Groww pricing](https://groww.in/pricing), [Groww reports help](https://groww.in/help/stocks/sx-reports/what-are-the-different-charges-mentioned-in-the-report)
- Verify final trading charges against Zerodha contract notes and DP debits against funds statements. Kite's order preview gives an estimate. Useful comparison cases include multiple executions of one order, partial delivery, repeat sales from the same holding, and trade dates on both sides of a tariff change. [Kite order charge estimates](https://support.zerodha.com/category/trading-and-markets/charts-and-orders/order/articles/charges-on-order-window), [Zerodha DP statement posting](https://support.zerodha.com/category/account-opening/resident-individual/ri-charges/articles/why-are-dp-charges-not-shown-in-the-contract-note)

## Buying power and simulation

Zerodha documents same-day buying credit for sales of settled holdings. Sales of T1 holdings and unsettled intraday profit have different availability. Both replay tariffs make net sale proceeds available immediately and reconcile charges as fills occur. Groww documents availability within 30 minutes for settled holdings and next-day availability for BTST. Fee reconciliation can use known executions. Fill-price and liquidity comparisons require suitable market observations in addition to the broker's billing records. [Zerodha holdings-sale credit](https://support.zerodha.com/category/trading-and-markets/margins/margin-leverage-and-product-and-order-types/articles/sell-holdings-credit), [Zerodha T1 holdings credit](https://support.zerodha.com/category/trading-and-markets/general-kite/kite-holdings/articles/t1-holdings-proceeds), [Groww sale proceeds](https://groww.in/help/stocks/sx-faq/when-will-i-get-the-money-after-selling-stocks), [Replay technical spec](../TECHNICAL-SPEC.md)

The presets cover regular cash-equity executions. Broker-initiated intraday square-off, auctions, financing, pledges, and payment or account service fees are outside these replay scenarios. [Zerodha pricing](https://zerodha.com/charges/), [Groww pricing](https://groww.in/pricing)
