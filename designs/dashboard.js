import {actions, allocation, byId, card, clearState, entries, entry, label, link, panelHeading, showDetail, value} from "./components.js?v=6";

const snapshots = {dec:"13 Dec 2026",nov:"12 Nov 2026"};
const assets = {equity:"Equity",debt:"Debt",fund:"Mutual funds",cash:"Cash"};
const horizons = {all:"All terms",long:"Long term",mid:"Mid term",short:"Short term",untagged:"Untagged"};
const stocks = {
  HDFCBANK:{cap:"Large cap",sector:"Financials"},
  INFY:{cap:"Large cap",sector:"Technology"},
  HINDUNILVR:{cap:"Large cap",sector:"Consumer"},
  FEDERALBNK:{cap:"Mid cap",sector:"Financials"},
  PERSISTENT:{cap:"Mid cap",sector:"Technology"},
  JYOTICNC:{cap:"Small cap",sector:"Industrials"},
  "Sample small-cap stock":{cap:"Small cap",sector:"Consumer"}
};
const holdings = [
  {asset:"equity",horizon:"long",symbol:"HDFCBANK",invested:145000,dec:150000,nov:148000},
  {asset:"equity",horizon:"long",symbol:"INFY",invested:130000,dec:135000,nov:126000},
  {asset:"equity",horizon:"long",symbol:"HINDUNILVR",invested:95000,dec:100000,nov:98000},
  {asset:"equity",horizon:"mid",symbol:"FEDERALBNK",invested:90000,dec:90000,nov:87500},
  {asset:"equity",horizon:"mid",symbol:"PERSISTENT",invested:75000,dec:80000,nov:79500},
  {asset:"equity",horizon:"short",symbol:"JYOTICNC",invested:65000,dec:69250,nov:67500},
  {asset:"fund",horizon:"long",name:"Sample broad-market equity fund",invested:210000,dec:224550,nov:218000,
    weights:{HDFCBANK:.35,INFY:.25,HINDUNILVR:.18,FEDERALBNK:.12}},
  {asset:"fund",horizon:"mid",name:"Sample mid and small-cap fund",invested:150000,dec:150000,nov:147000,
    weights:{PERSISTENT:.36,FEDERALBNK:.18,JYOTICNC:.14,"Sample small-cap stock":.12}},
  {asset:"debt",horizon:"long",name:"Fixed income",invested:180000,dec:187275,nov:184000},
  {asset:"cash",horizon:"untagged",name:"Portfolio cash",invested:60000,dec:62425,nov:60700}
];
const caps = [
  {name:"Large cap",color:"var(--chart-large)",tones:["var(--chart-large-1)","var(--chart-large-2)","var(--chart-large-3)"]},
  {name:"Mid cap",color:"var(--chart-mid)",tones:["var(--chart-mid-1)","var(--chart-mid-2)"]},
  {name:"Small cap",color:"var(--chart-small)",tones:["var(--chart-small-1)","var(--chart-small-2)"]}
];
const initialFilters = () => ({snapshot:"dec",assets:Object.keys(assets),horizon:"all"});
let filters = initialFilters();
let basis = "current";
let includeFunds = false;
const rupees = new Intl.NumberFormat("en-IN",{style:"currency",currency:"INR",maximumFractionDigits:0});
const pct = new Intl.NumberFormat("en-IN",{style:"percent",maximumFractionDigits:2});
const sum = (list,fn) => list.reduce((total,item)=>total+fn(item),0);
const share = (amount,total) => total ? amount/total : 0;
const formatSigned = amount => (amount>0?"+":"")+rupees.format(amount);
function portfolioView(currentFilters,activeBasis,lookThrough) {
  const rows = holdings.filter(holding=>currentFilters.assets.includes(holding.asset) &&
    (currentFilters.horizon==="all"||holding.horizon===currentFilters.horizon));
  const amount = holding => activeBasis==="invested"?holding.invested:holding[currentFilters.snapshot];
  const invested = sum(rows,holding=>holding.invested);
  const current = sum(rows,holding=>holding[currentFilters.snapshot]);
  const total = sum(rows,amount);
  const exposure = new Map();
  function add(symbol,value) {exposure.set(symbol,(exposure.get(symbol)||0)+value);}
  for (const row of rows) {
    if (row.symbol) add(row.symbol,amount(row));
    if (lookThrough && row.weights) {
      for (const [stock,weight] of Object.entries(row.weights)) add(stock,amount(row)*weight);
    }
  }
  const constituents = [...exposure].map(([symbol,value])=>({symbol,value,...stocks[symbol]}));
  const groups = caps.map(cap=>{
    const items = constituents.filter(stock=>stock.cap===cap.name).sort((a,b)=>b.value-a.value);
    return {...cap,items,value:sum(items,s=>s.value)};
  });
  const equity = sum(groups,g=>g.value);
  const sectors = new Map();
  for (const stock of constituents) sectors.set(stock.sector,(sectors.get(stock.sector)||0)+stock.value);
  const orderedSectors = [...sectors].sort((a,b)=>b[1]-a[1]);
  const positionSizes = rows.map(amount).sort((a,b)=>b-a);
  return {
    rows,invested,current,total,equity,groups,orderedSectors,
    allocation:Object.entries(assets).map(([id,name])=>[name,sum(rows.filter(h=>h.asset===id),amount)]),
    largest:positionSizes[0]||0,topFive:sum(positionSizes.slice(0,5),n=>n),funds:rows.some(row=>row.asset==="fund")
  };
}

const runs = [
  {id:18, name:"Infosys recorded entry v2", status:"Running", allocation:"₹50,000", pnl:"+₹640.00"},
  {id:17, name:"Infosys recorded entry v1", status:"Paused", allocation:"₹50,000", pnl:"−₹125.00"}
];
const orders = [
  {id:204,date:"2026-11-12",time:"10:42",side:"Buy",quantity:8,status:"Filled",run:18},
  {id:203,date:"2026-11-12",time:"10:16",side:"Buy",quantity:5,status:"Needs review",run:17},
  {id:202,date:"2026-11-12",time:"09:48",side:"Sell",quantity:4,status:"Filled",run:18},
  {id:201,date:"2026-11-11",time:"11:25",side:"Sell",quantity:2,status:"Filled",run:17},
  {id:200,date:"2026-11-10",time:"10:08",side:"Buy",quantity:6,status:"Filled",run:17}
];
const latestOrderDate = orders[0].date;
let orderDates = {from:latestOrderDate,to:latestOrderDate};
const orderDateFormat = new Intl.DateTimeFormat("en-IN",{day:"numeric",month:"short",year:"numeric",timeZone:"UTC"});
const formatOrderDate = date => orderDateFormat.format(new Date(date+"T00:00:00Z"));
function ordersInRange({from,to}) {
  return orders.filter(order=>order.date>=from&&order.date<=to);
}
const details = {
  "paper-account":["Paper account","₹1,00,000 in settled paper cash, less ₹12,500 reserved for open buys, leaves ₹87,500 available to trade."],
  "review-run":["Review paper run #17","The recorded feed recovered. Order #203 is still flagged for review before this paper run resumes."]
};
for (const order of orders) {
  details["order-"+order.id] = ["Paper order #"+order.id, order.side+" "+order.quantity+" INFY at "+order.time+" IST, sample session "+formatOrderDate(order.date)+". Run #"+order.run+". Status: "+order.status+"."];
}
const cards = {
  strategies: span => card("strategies",span,{title:"Deployed strategies",note:"Simulated execution · P&amp;L before fees",badge:label("1 running","green"),body:entries(runs.map(run=>entry(run.name,"Run #"+run.id+" · "+run.allocation+" allocated",value(run.pnl)+label(run.status,run.id===18?"green":"amber"))))+actions(link("Open paper account","paper-account"))}),
  orders: span => card("orders",span,{
    title:"Order Book",
    note:'<span id="order-range-summary" role="status"></span>',
    badge:'<button class="icon-button" type="button" id="order-filter-toggle" aria-label="Filter orders by date" title="Filter orders by date" aria-haspopup="dialog" aria-controls="order-filter-dialog"><svg class="icon" aria-hidden="true"><use href="#i-filter"/></svg></button>',
    body:'<div id="order-entries"></div>'
  }),

};
const sectorColors = ["var(--chart-large)","var(--chart-mid)","var(--chart-small)","var(--chart-sector-4)","var(--chart-sector-5)","var(--chart-sector-6)","var(--chart-sector-7)"];
const pointOnRing = (radius,angle) => {
  const radians = (angle-90)*Math.PI/180;
  return [120+radius*Math.cos(radians),120+radius*Math.sin(radians)];
};
function ringPath(start,end,inside,outside) {
  const p = (radius,angle) => pointOnRing(radius,angle).map(n=>n.toFixed(4)).join(" ");
  const span = end-start;
  const arc = (radius,a,b,sweep) => "A "+radius+" "+radius+" 0 "+(Math.abs(b-a)>180?1:0)+" "+sweep+" "+p(radius,b);
  if (span>=359.9999) {
    const middle = start+180;
    return "M "+p(outside,start)+" "+arc(outside,start,middle,1)+" "+arc(outside,middle,end,1)+
      " L "+p(inside,end)+" "+arc(inside,end,middle,0)+" "+arc(inside,middle,start,0)+" Z";
  }
  return "M "+p(outside,start)+" "+arc(outside,start,end,1)+" L "+p(inside,end)+" "+arc(inside,end,start,0)+" Z";
}
function ringSegments(items,total,inside,outside,group) {
  let start = 0;
  return items.filter(item=>item.value>0).map((item,index)=>{
    const end = Math.min(start+360*item.value/total,360);
    const middle = (start+end)/2;
    const [x,y] = pointOnRing(7,middle);
    const segment = {...item,key:group+"-"+index,path:ringPath(start,end,inside,outside),x:x-120,y:y-120,percent:pct.format(item.value/total)};
    start = end;
    return segment;
  });
}
function chartMarkup(title,segments,legend,footer="") {
  const visible = segments.map(s=>'<path data-drawn="'+s.key+'" data-x="'+s.x+'" data-y="'+s.y+'" d="'+s.path+'" fill="'+s.color+'" class="chart-segment"/>').join("");
  const hitAreas = segments.map(s=>'<path d="'+s.path+'" class="chart-target" fill="transparent" aria-hidden="true" data-segment="'+s.key+'"/>').join("");
  const controls = legend.map(s=>'<button class="chart-legend-row" type="button" data-segment="'+s.key+'" data-name="'+s.name+'" data-percent="'+s.percent+'" aria-pressed="false"><span class="swatch" style="--swatch:'+s.color+'"></span><span>'+s.name+'</span><strong>'+s.percent+'</strong></button>').join("");
  return '<div class="chart-interactive" data-chart-title="'+title+'"><div class="chart-body"><div class="chart-graphic"><svg viewBox="0 0 240 240" aria-hidden="true" focusable="false">'+visible+hitAreas+'</svg>'+
    '<div class="chart-center" aria-hidden="true"><span data-chart-value></span><span data-chart-name>'+title+'</span></div></div><div class="chart-legend" aria-label="'+title+' breakdown">'+controls+'</div></div>'+footer+'</div>';
}
function renderStocks(view,withFunds) {
  const heading = panelHeading("Stocks",withFunds?"Includes stocks from selected mutual funds":"Direct equity by market cap");
  if (!view.equity) return heading+clearState("No stock exposure for these filters. Select equity or include stocks from selected mutual funds.");
  const inner = ringSegments(view.groups.map(group=>({...group,name:group.name})),view.equity,53,79,"cap");
  const outer = ringSegments(view.groups.flatMap(group=>group.items.map((stock,index)=>({
    name:stock.symbol,value:stock.value,color:group.tones[index%group.tones.length]
  }))),view.equity,81,103,"stock");
  const controls = '<details class="constituents"><summary>Individual stocks</summary><div class="chart-legend stock-list">'+outer.map(s=>
    '<button class="chart-legend-row" type="button" data-segment="'+s.key+'" data-name="'+s.name+'" data-percent="'+s.percent+'" aria-pressed="false"><span class="swatch" style="--swatch:'+s.color+'"></span><span>'+s.name+'</span><strong>'+s.percent+'</strong></button>').join("")+'</div></details>';
  return heading+chartMarkup("Stocks",[...inner,...outer],inner,controls);
}
function renderSectors(view,withFunds) {
  const heading = panelHeading("Sectors",withFunds?"Includes stocks from selected mutual funds":"Share of direct equity");
  if (!view.equity) return heading+clearState("No stock exposure for these filters.");
  const slices = ringSegments(view.orderedSectors.map(([name,value],index)=>({name,value,color:sectorColors[index%sectorColors.length]})),view.equity,60,103,"sector");
  return heading+chartMarkup("Sectors",slices,slices);
}
function bindChart(container) {
  if (!container) return;
  const centerValue=container.querySelector("[data-chart-value]");
  const centerName=container.querySelector("[data-chart-name]");
  const buttons=[...container.querySelectorAll("button[data-segment]")];
  const controls=new Map(buttons.map(button=>[button.dataset.segment,button]));
  const drawing=[...container.querySelectorAll("[data-drawn]")];
  let pinned=null;
  let hovered=null;
  let focused=null;
  function paint() {
    const active=hovered||focused||pinned;
    const item=controls.get(active);
    centerValue.textContent=item?.dataset.percent||"";
    centerName.textContent=item?.dataset.name||container.dataset.chartTitle;
    for (const path of drawing) {
      const activePath=path.dataset.drawn===active;
      path.classList.toggle("highlighted",activePath);
      path.setAttribute("transform",activePath?"translate("+path.dataset.x+" "+path.dataset.y+")":"");
    }
    for (const button of buttons) {
      button.setAttribute("aria-pressed",String(button.dataset.segment===pinned));
      button.classList.toggle("highlighted",button.dataset.segment===active);
    }
  }
  function select(key) {
    pinned=pinned===key?null:key;
    hovered=null;
    focused=null;
    paint();
  }
  for (const target of container.querySelectorAll("[data-segment]")) {
    const key=target.dataset.segment;
    target.addEventListener("pointerenter",event=>{if(event.pointerType!=="touch"){hovered=key;paint();}});
    target.addEventListener("pointerleave",()=>{hovered=null;paint();});
    target.addEventListener("click",()=>select(key));
  }
  for (const button of buttons) {
    button.addEventListener("focus",()=>{focused=button.dataset.segment;paint();});
    button.addEventListener("blur",()=>{focused=null;paint();});
  }
  container.addEventListener("keydown",event=>{
    if(event.key==="Escape"){pinned=null;hovered=null;focused=null;paint();}
  });
}

function renderOverview() {
  const portfolio = portfolioView(initialFilters(),"current",false);
  const pnl = portfolio.current-portfolio.invested;
  byId("invested-total").textContent = rupees.format(portfolio.invested);
  byId("current-total").textContent = rupees.format(portfolio.current);
  byId("pnl-total").classList.toggle("loss",pnl<0);
  byId("pnl-total").classList.toggle("profit",pnl>0);
  byId("pnl-total").innerHTML = formatSigned(pnl)+(portfolio.invested?'<small> ('+pct.format(share(pnl,portfolio.invested))+')</small>':"");
}
function softenRefresh(element) {
  if (!element.animate || window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
  element.getAnimations?.().forEach(animation=>animation.cancel());
  element.animate([{opacity:.72},{opacity:1}],{duration:150,easing:"ease-out"});
}
function renderHoldings(withMotion=false) {
  const selected = portfolioView(filters,basis,includeFunds);
  const lookThroughControl = byId("include-funds");
  lookThroughControl.disabled = !selected.funds;
  lookThroughControl.checked = includeFunds;
  const view = selected;
  const withFunds = includeFunds && view.funds;
  byId("snapshot-chip").textContent = snapshots[filters.snapshot];
  document.querySelectorAll("[data-asset-chip]").forEach(chip=>chip.setAttribute("aria-pressed",String(filters.assets.includes(chip.dataset.assetChip))));
  const more = filters.assets.filter(asset=>asset==="fund"||asset==="cash").length;
  const moreButton = byId("more-assets");
  moreButton.textContent = more? "+"+more:"More assets";
  moreButton.setAttribute("aria-label",more?more+" additional asset types selected":"Choose more asset types");
  byId("filter-caption").textContent = view.rows.length+" "+(view.rows.length===1?"holding":"holdings")+" · "+horizons[filters.horizon]+
    (filters.assets.length===4?" · All asset types":filters.assets.length?" · "+filters.assets.map(asset=>assets[asset]).join(", "):" · No asset types selected");
  byId("basis-note").textContent = basis==="current"?"Breakdowns by current value":"Breakdowns by invested value";
  byId("asset-content").innerHTML = '<p>Share of filtered holdings</p>'+
    (view.total?allocation(view.allocation.filter(([,n])=>n>0).map(([name,n])=>[name,pct.format(share(n,view.total))])):clearState("No holdings match these filters."));
  const existingBreakdown = byId("cap-panel").querySelector("details");
  byId("cap-panel").innerHTML = renderStocks(view,withFunds);
  if (existingBreakdown?.open) {
    const updatedBreakdown = byId("cap-panel").querySelector("details");
    if (updatedBreakdown) updatedBreakdown.open = true;
  }
  byId("sector-panel").innerHTML = renderSectors(view,withFunds);
  bindChart(byId("cap-panel").querySelector(".chart-interactive"));
  bindChart(byId("sector-panel").querySelector(".chart-interactive"));
  byId("risk-content").innerHTML = '<p>Share of filtered holdings</p>'+
    (view.total?allocation([
      ["Largest position",pct.format(share(view.largest,view.total))],
      ["Top five positions",pct.format(share(view.topFive,view.total))],
      ["Largest stock sector",view.equity?pct.format(share(view.orderedSectors[0][1],view.equity))+" of stocks":"—"]
    ])+'<p class="card-note">Funds count as single positions in the first two measures.</p>':clearState("No holdings match these filters."));
  if (withMotion) {
    softenRefresh(byId("cap-panel"));
    softenRefresh(byId("sector-panel"));
  }

}
function renderOrders(withMotion=false) {
  const visible = ordersInRange(orderDates);
  const {from,to} = orderDates;
  const range = from===to?formatOrderDate(from):formatOrderDate(from)+" – "+formatOrderDate(to);
  byId("order-range-summary").textContent = "Paper orders · "+range+" · IST";
  byId("order-entries").innerHTML = visible.length
    ? entries(visible.map(order=>entry("INFY · "+order.side+" "+order.quantity,
        "#"+order.id+" · "+(from===to?"":formatOrderDate(order.date)+" · ")+order.time+" IST · Run #"+order.run,
        label(order.status,order.status==="Filled"?"green":"amber")+link("Order details","order-"+order.id))))
    : clearState("No paper orders in this date range.");
  if (withMotion) softenRefresh(byId("order-entries"));
}
function setOrderDateInputs({from,to}) {
  byId("order-from").value=from;
  byId("order-to").value=to;
  byId("order-to").setCustomValidity("");
}
function populateFilters(form) {
  form.elements.snapshot.value = filters.snapshot;
  form.querySelectorAll('[name="asset"]').forEach(input=>input.checked=filters.assets.includes(input.value));
  form.querySelectorAll('[name="horizon"]').forEach(input=>input.checked=input.value===filters.horizon);
}
byId("holdings-breakdown").outerHTML = `
<section class="insights" aria-labelledby="insights-title">
  <div class="insights-heading">
    <h2 id="insights-title">Holdings breakdown</h2>
  <div class="filter-bar" aria-label="Holdings filters">
    <button class="filter-chip active" id="snapshot-chip" type="button" data-open-filters aria-haspopup="dialog"></button>
    <button class="filter-chip" type="button" data-asset-chip="equity" aria-pressed="true">Equity</button>
    <button class="filter-chip" type="button" data-asset-chip="debt" aria-pressed="true">Debt</button>
    <button class="filter-chip" type="button" id="more-assets" data-open-filters aria-haspopup="dialog"></button>
    <button class="filter-chip" type="button" data-open-filters aria-haspopup="dialog"><svg class="icon" viewBox="0 0 24 24" aria-hidden="true"><path d="M5 4v6m0 4v6m7-16v10m0 4v2m7-16v2m0 4v10M2 10h6m1 4h6m1-8h6"/></svg>Filter</button>
  </div>
  </div>
  <p class="filter-caption" id="filter-caption" role="status"></p>
    <div class="basis-tools">
      <fieldset>
        <legend>Allocation basis</legend>
        <label><input name="basis" type="radio" value="current" checked> Current</label>
        <label><input name="basis" type="radio" value="invested"> Invested</label>
      </fieldset>
      <label class="look-through"><input type="checkbox" id="include-funds"> <span>Include stocks from mutual funds</span></label>
      <span class="valuation-label" id="basis-note"></span>
    </div>
  <div class="grid analysis-grid">
    <div class="card" id="cap-panel"></div>
    <div class="card" id="sector-panel"></div>
    <div class="summary-stack">
      <details class="card compact-card lavender" id="asset-panel" name="holdings-summaries" open>
        <summary>Asset allocation</summary>
        <div id="asset-content" class="compact-content"></div>
      </details>
      <details class="card compact-card peach" id="risk-panel" name="holdings-summaries">
        <summary>Concentration</summary>
        <div id="risk-content" class="compact-content"></div>
      </details>
    </div>
  </div>
</section>
<dialog class="dialog" id="holdings-filter-dialog" aria-labelledby="holdings-filter-title">
  <header><h2 id="holdings-filter-title">Filter holdings</h2></header>
  <form id="holdings-filter">
    <div class="filter-fields">
      <label>Snapshot <select name="snapshot"><option value="dec">13 Dec 2026</option><option value="nov">12 Nov 2026</option></select></label>
      <fieldset><legend>Asset types</legend><div>
        <label><input type="checkbox" name="asset" value="equity" checked> Equity</label>
        <label><input type="checkbox" name="asset" value="debt" checked> Debt</label>
        <label><input type="checkbox" name="asset" value="fund" checked> Mutual funds</label>
        <label><input type="checkbox" name="asset" value="cash" checked> Cash</label>
      </div></fieldset>
      <fieldset><legend>Holding horizon</legend><div>
        <label><input type="radio" name="horizon" value="all" checked> All terms</label>
        <label><input type="radio" name="horizon" value="long"> Long term</label>
        <label><input type="radio" name="horizon" value="mid"> Mid term</label>
        <label><input type="radio" name="horizon" value="short"> Short term</label>
        <label><input type="radio" name="horizon" value="untagged"> Untagged</label>
      </div></fieldset>
    </div>
    <div class="filter-footer"><button class="action" type="button" id="reset-filters">Reset</button><button class="action" type="button" id="cancel-filters">Cancel</button><button class="action primary" type="submit">Apply filters</button></div>
  </form>
</dialog>
`;

byId("holdings-filter").addEventListener("submit",event=>{
  event.preventDefault();
  const values = new FormData(event.currentTarget);
  filters = {snapshot:values.get("snapshot"),horizon:values.get("horizon"),assets:values.getAll("asset")};
  byId("holdings-filter-dialog").close();
  renderHoldings(true);
});
byId("reset-filters").addEventListener("click",()=>byId("holdings-filter").reset());
byId("cancel-filters").addEventListener("click",()=>byId("holdings-filter-dialog").close());
document.querySelectorAll('[name="basis"]').forEach(input=>input.addEventListener("change",event=>{
  if (!event.target.checked) return;
  basis = event.target.value;
  renderHoldings(true);
}));
byId("include-funds").addEventListener("change",event=>{
  includeFunds = event.target.checked;
  renderHoldings(true);
});
document.addEventListener("click",event=>{
  const trigger = event.target.closest("[data-preview], [data-open-filters], [data-asset-chip]");
  if (!trigger) return;
  if ("openFilters" in trigger.dataset) {
    populateFilters(byId("holdings-filter"));
    byId("holdings-filter-dialog").showModal();
  } else if (trigger.dataset.assetChip) {
    const asset = trigger.dataset.assetChip;
    filters.assets = filters.assets.includes(asset) ? filters.assets.filter(id=>id!==asset) : [...filters.assets,asset];
    renderHoldings(true);
  } else if (details[trigger.dataset.preview]) {
    showDetail(...details[trigger.dataset.preview]);
  }
});
renderHoldings();

if (byId("layout")) {
  byId("layout").innerHTML = cards.strategies(5)+cards.orders(7);
  byId("order-filter-toggle").addEventListener("click",()=>{
    setOrderDateInputs(orderDates);
    byId("order-filter-dialog").showModal();
  });
  byId("reset-order-dates").addEventListener("click",()=>setOrderDateInputs({from:latestOrderDate,to:latestOrderDate}));
  byId("cancel-order-filter").addEventListener("click",()=>byId("order-filter-dialog").close());
  byId("order-filter").addEventListener("input",()=>byId("order-to").setCustomValidity(""));
  byId("order-filter").addEventListener("submit",event=>{
    event.preventDefault();
    const from=byId("order-from").value;
    const toInput=byId("order-to");
    const to=toInput.value;
    if (from>to) {
      toInput.setCustomValidity("The end date must be on or after the start date.");
      toInput.reportValidity();
      return;
    }
    orderDates={from,to};
    byId("order-filter-dialog").close();
    renderOrders(true);
  });
  renderOrders();
  renderOverview();
}
