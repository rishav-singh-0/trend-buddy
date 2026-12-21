export const byId = id => document.getElementById(id);

const pages = [
  {id:"dashboard", title:"Dashboard", icon:"dashboard"},
  {id:"portfolio", title:"Portfolio", icon:"portfolio"},
  {id:"strategies", title:"Strategies", icon:"strategies"},
  {id:"backtests", title:"Backtests", icon:"backtests"},
  {id:"market-data", title:"Market Data", icon:"market"},
  {id:"deploy", title:"Deploy", icon:"paper"}
];

function pageHref(id) {
  const {searchParams} = new URL(location.href);
  const query = new URLSearchParams();
  const theme = searchParams.get("theme");
  const broker = searchParams.get("broker")?.trim();
  if (["light","dark","system"].includes(theme)) query.set("theme",theme);
  if (broker) query.set("broker",broker);
  return "./"+id+".html"+(query.size?"?"+query:"");
}

export function showDetail(title, copy) {
  byId("details-title").textContent = title;
  byId("details-copy").textContent = copy;
  byId("details-dialog").showModal();
}

function shellMarkup(page) {
  const dashboardHref = pageHref("dashboard");
  const live = page.id === "deploy" && new URLSearchParams(location.search).get("mode") === "live";
  const navigation = pages.map(item => `
    <a class="nav-link" href="${pageHref(item.id)}" data-shell-page="${item.id}" title="${item.title}"${item===page?' aria-current="page"':""}>
      <svg class="icon" aria-hidden="true"><use href="#i-${item.icon}"/></svg><span class="nav-label">${item.title}</span>
    </a>`).join("");
  return `<svg xmlns="http://www.w3.org/2000/svg" width="0" height="0" aria-hidden="true" style="position:absolute">
  <symbol id="i-collapse" viewBox="0 0 24 24"><rect x="3" y="4" width="18" height="16" rx="2"/><path d="M9 4v16m7-11-3 3 3 3"/></symbol>
  <symbol id="i-bell" viewBox="0 0 24 24"><path d="M18 8a6 6 0 0 0-12 0c0 7-3 7-3 9h18c0-2-3-2-3-9m-8 12a2 2 0 0 0 4 0"/></symbol>
  <symbol id="i-settings" viewBox="0 0 24 24"><path d="m10 3-.6 2.4-2 .8-2.2-1.2-2.1 2.1 1.2 2.2-.8 2L1 12l1 2.9 2.5.4.8 2-1 2.2 2.1 1.8 2.2-1.2 2 .8.5 2.1h2.8l.6-2.1 2-.8 2.2 1 2-2-1.2-2.2.8-2 2.7-.6v-2.8l-2.7-.6-.8-2 1.2-2.2-2-2-2.2 1.2-2-.8-.6-2.4z" transform="translate(1 0) scale(.92)"/><circle cx="12" cy="12" r="2.7"/></symbol>
  <symbol id="i-dashboard" viewBox="0 0 24 24"><rect x="3" y="3" width="7" height="7" rx="1"/><rect x="14" y="3" width="7" height="7" rx="1"/><rect x="3" y="14" width="7" height="7" rx="1"/><rect x="14" y="14" width="7" height="7" rx="1"/></symbol>
  <symbol id="i-strategies" viewBox="0 0 24 24"><path d="M5 5v14m7-14v14m7-14v14M3 9h4m3 6h4m3-6h4"/></symbol>
  <symbol id="i-backtests" viewBox="0 0 24 24"><path d="M7 7H3V3m0 4a9 9 0 1 1 1 12m8-11v5l3 2"/></symbol>
  <symbol id="i-market" viewBox="0 0 24 24"><path d="M5 19V9m7 10V5m7 14v-7M3 21h18"/></symbol>
  <symbol id="i-filter" viewBox="0 0 24 24"><path d="M5 4v6m0 4v6m7-16v10m0 4v2m7-16v2m0 4v10M2 10h6m1 4h6m1-8h6"/></symbol>
  <symbol id="i-portfolio" viewBox="0 0 24 24"><rect x="3" y="7" width="18" height="14" rx="2"/><path d="M8 7V5a1 1 0 0 1 1-1h6a1 1 0 0 1 1 1v2M3 13h18m-10 0v2h2v-2"/></symbol>
  <symbol id="i-paper" viewBox="0 0 24 24"><rect x="3" y="6" width="18" height="13" rx="2"/><path d="M3 10h18m-6 5h3"/></symbol>
</svg>
<div class="app">
  <aside class="rail" aria-label="Workspace sidebar">
    <div class="rail-head">
      <a class="brand" href="${dashboardHref}" data-shell-page="dashboard"><span class="brand-mark" aria-hidden="true">TB</span>Trend Buddy</a>
    </div>
    <nav aria-label="Workspace navigation" id="workspace-nav">
      ${navigation}
    </nav>
    <div class="rail-bottom"><div class="rail-footer"><strong>NSE cash equity</strong><small>Recorded market data</small></div>
      <button class="icon-button" type="button" id="collapse" aria-controls="workspace-nav" aria-expanded="true" aria-label="Collapse sidebar" title="Collapse sidebar"><svg class="icon collapse-icon" aria-hidden="true"><use href="#i-collapse"/></svg></button>
    </div>
  </aside>
  <div class="workspace">
    <header class="topbar">
      <span class="crumb">Workspace / <strong>${page.title}</strong></span>
      <div class="top-right">
        <div class="top-status" aria-label="Trading status">
          <span class="sample">Sample data</span><span class="pill dot ${live ? "amber" : "paper"}">${live ? "Live market" : "Paper mode"}</span><span class="pill dot" role="status" data-broker-status>Broker disconnected</span>
        </div>
        <div class="top-tools">
          <button class="icon-button" type="button" id="notifications" aria-controls="notifications-dropdown" aria-expanded="false" aria-label="Notifications, 1 unread" title="Notifications"><svg class="icon" aria-hidden="true"><use href="#i-bell"/></svg><span class="unread" id="unread-dot" aria-hidden="true"></span></button>
          <button class="icon-button" type="button" id="settings" aria-controls="settings-dropdown" aria-expanded="false" aria-label="Settings" title="Settings"><svg class="icon" aria-hidden="true"><use href="#i-settings"/></svg></button>
          <section class="top-dropdown" id="notifications-dropdown" aria-labelledby="notifications-title" hidden>
            <header><h2 id="notifications-title">Notifications</h2><span class="pill amber" id="notification-count">1 unread</span></header>
            <div class="notice-item"><strong>Paper run #17 needs review</strong><p>The recorded feed recovered. Review order #203 before resuming.</p></div>
            <footer><button class="text-action" type="button" id="mark-read">Mark all as read</button></footer>
          </section>
          <section class="top-dropdown" id="settings-dropdown" aria-labelledby="settings-title" hidden>
            <header><h2 id="settings-title">Settings</h2></header>
            <label class="theme-switch">
              <span>Dark mode</span>
              <input type="checkbox" role="switch" data-theme-toggle>
              <span class="theme-switch-track" aria-hidden="true"></span>
            </label>
          </section>
        </div>
      </div>
    </header>
  </div>
</div>
<dialog class="dialog" id="details-dialog" aria-labelledby="details-title" aria-describedby="details-copy">
  <header><h2 id="details-title"></h2></header><p id="details-copy"></p>
  <footer><form method="dialog"><button class="action">Close</button></form></footer>
</dialog>`;
}

class TrendShell extends HTMLElement {
  static observedAttributes = ["connected-broker"];

  attributeChangedCallback(_name,_previous,broker) {
    this.renderBrokerStatus(broker);
  }

  renderBrokerStatus(broker) {
    const status = this.querySelector("[data-broker-status]");
    if (!status) return;
    const name = broker?.trim();
    status.textContent = name ? "Broker: "+name : "Broker disconnected";
    status.classList.toggle("broker-connected",Boolean(name));
  }

  connectedCallback() {
    if (this.querySelector(".app")) return;
    const page = pages.find(item => item.id === this.getAttribute("page")) || pages[0];
    const content = [...this.childNodes];
    const template = document.createElement("template");
    template.innerHTML = shellMarkup(page);
    template.content.querySelector(".workspace").append(...content);
    this.replaceChildren(template.content);
    this.renderBrokerStatus(this.getAttribute("connected-broker") ?? new URL(location.href).searchParams.get("broker"));
    bindShell();
    window.addEventListener("trend-buddy-theme-change",()=>{
      this.querySelectorAll("[data-shell-page]").forEach(link => {
        link.href = pageHref(link.dataset.shellPage);
      });
    });
    window.TrendBuddyTheme?.refresh();
  }
}

customElements.define("trend-shell", TrendShell);

export const value = text => '<strong class="amount">'+text+'</strong>';
export const label = (text,color="") => '<span class="pill '+color+'">'+text+'</span>';
export const link = (text,target) => '<button class="text-action" type="button" data-preview="'+target+'">'+text+' <span aria-hidden="true">›</span></button>';
export const allocation = pairs => '<dl class="allocation">'+pairs.map(([name,amount])=>'<div><dt>'+name+'</dt><dd class="amount">'+amount+'</dd></div>').join("")+'</dl>';
export const actions = (...links) => '<div class="card-actions">'+links.join("")+'</div>';
export const entry = (name,meta,right) => '<div class="entry"><div><h3>'+name+'</h3><p>'+meta+'</p></div><div>'+right+'</div></div>';
export const entries = rows => '<div class="entries">'+rows.join("")+'</div>';
export function card(id,span,{title,note="",tone="",badge="",body="",wide=false}) {
  return '<section id="'+id+'" aria-labelledby="'+id+'-title" class="card '+tone+(wide?' wide':'')+'" style="--span:'+span+'"><div class="card-head"><div><h2 id="'+id+'-title">'+title+'</h2>'+(note?'<p>'+note+'</p>':'')+'</div>'+badge+'</div>'+body+'</section>';
}
export function panelHeading(title,note) {
  return '<div class="card-head"><div><h2>'+title+'</h2><p>'+note+'</p></div></div>';
}
export function clearState(message) {return '<p class="status-empty">'+message+'</p>';}

function read(key) {try {return localStorage.getItem("trend-buddy-content:"+key)==="true";} catch {return false;}}
function save(key,value) {try {localStorage.setItem("trend-buddy-content:"+key,String(value));} catch {}}
function setSidebar(collapsed) {
  document.body.classList.toggle("rail-collapsed",collapsed);
  const toggle = byId("collapse");
  toggle.setAttribute("aria-expanded",String(!collapsed));
  toggle.setAttribute("aria-label",collapsed?"Expand sidebar":"Collapse sidebar");
  toggle.title = collapsed?"Expand sidebar":"Collapse sidebar";
  save("sidebar",collapsed);
}
function setRead(isRead) {
  byId("unread-dot").hidden = isRead;
  byId("notification-count").textContent = isRead ? "Read" : "1 unread";
  byId("notifications").setAttribute("aria-label",isRead?"Notifications":"Notifications, 1 unread");
  byId("mark-read").hidden = isRead;
  save("notifications-read",isRead);
}

function bindShell() {
  byId("collapse").addEventListener("click",()=>setSidebar(!document.body.classList.contains("rail-collapsed")));
  const dropdowns = ["notifications","settings"];
  function syncDropdown(active) {
    for (const key of dropdowns) {
      byId(key+"-dropdown").hidden = key!==active;
      byId(key).setAttribute("aria-expanded",String(key===active));
    }
  }
  for (const key of dropdowns) {
    byId(key).addEventListener("click",()=>{
      syncDropdown(byId(key+"-dropdown").hidden?key:null);
    });
  }
  document.addEventListener("keydown",event=>{
    if (event.key!=="Escape") return;
    const active=dropdowns.find(key=>!byId(key+"-dropdown").hidden);
    if (!active) return;
    syncDropdown(null);
    byId(active).focus();
  });
  byId("mark-read").addEventListener("click",()=>{
    setRead(true);
    byId("notifications").focus();
  });
  document.addEventListener("click",event=>{
    if (!event.target.closest(".top-tools")) syncDropdown(null);
  });
  setSidebar(read("sidebar"));
  setRead(read("notifications-read"));
}
