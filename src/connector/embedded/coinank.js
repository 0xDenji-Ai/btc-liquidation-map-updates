(({scope,previous})=>{
    // Recover through the site's own session retry button while leaving credential entry to the user.
    const verifying = document.body.innerText.includes("暂时无法确认你的登录状态");
    if (verifying) {
        const retry=[...document.querySelectorAll("button,[role=button]")].find(b=>b.innerText.trim()==="重试" && b.getClientRects().length);
        if (retry && (!window.fsLoginRetryAt || Date.now()-window.fsLoginRetryAt>30000)) {
            window.fsLoginRetryAt=Date.now();
            retry.click();
        }

    }
    const aggregate = scope !== "Binance";
    const heading = [...document.querySelectorAll("h2")].find(h => h.textContent.trim() === (aggregate ? "BTC 清算地图" : "Binance/BTCUSDT 清算地图"));
    if (!heading) return {error:"CoinAnk 内置页加载中"};
    let panel = heading.parentElement;
    while (panel && !panel.querySelector("x-vue-echarts")) panel = panel.parentElement;
    const summary = (panel?.innerText.split("\nBTC 清算地图")[aggregate ? 1 : 0] ?? "").split("清算地图读图说明")[0];
    if (!summary.split("\n").includes(aggregate ? "BTC" : "Binance/BTCUSDT") || !summary.split("\n").includes("1d")) return {error:"等待登录或选择币安 1d 图"};
    if (summary.includes("请登录")) return {error:"CoinAnk 请在软件内登录"};
    const fetched = summary.match(/获取于\s*(\d\d)-(\d\d) (\d\d):(\d\d):(\d\d)/);
    if (summary.includes("更新失败")) return {error:verifying?"CoinAnk 登录校验失败，可在登录页切换站点":"网页未取得新数据"};
    if (!fetched) return {error:"CoinAnk 图表加载中"};
    const now = new Date();
    const stamp = new Date(now.getFullYear(), +fetched[1]-1, +fetched[2], +fetched[3], +fetched[4], +fetched[5]);
    if (stamp - now > 180 * 86400000) stamp.setFullYear(stamp.getFullYear()-1);
    if (stamp - now > 10000 || now - stamp > 90000) return {error:"网页刷新滞后"};
    if (+stamp === previous) return {unchanged:true};
    const chart = [...panel.querySelectorAll("x-vue-echarts")].find(c=>heading.compareDocumentPosition(c) & Node.DOCUMENT_POSITION_FOLLOWING);
    if (!chart || [...panel.querySelectorAll("h2")].filter(h=>h.compareDocumentPosition(chart) & Node.DOCUMENT_POSITION_FOLLOWING).pop() !== heading) return {error:"等待单交易所图表"};
    function findOption(node) {
        if (!node) return;
        if (node.el === chart && node.component?.props.option) return node.component.props.option;
        let found = findOption(node.component?.subTree) || findOption(node.suspense?.activeBranch);
        if (!found && Array.isArray(node.children)) {
            for (const child of node.children) { found = findOption(child); if (found) break; }
        }
        return found;
    }
    const opt = findOption(document.querySelector("#__nuxt")?._vnode);
    const prices = opt?.xAxis?.[0]?.data;
    if (!prices || prices.length > 50000) return {error:"网页价格轴不可读"};
    const mark = Number(opt.series.find(s=>s.name==="currentPrice")?.markLine?.label?.formatter?.match(/[\d.]+$/)?.[0]);
    const venueBars = opt?.series.filter(s=>s.type==="bar" && s.name!=="currentPrice");
    const venues = [["Binance"],["OKX","Okex"],["Bybit"]];
    const names = venues.flat();
    const bars = aggregate ? (scope === "All" ? [...venues.map(v=>venueBars.filter(s=>v.includes(s.name))),venueBars.filter(s=>!names.includes(s.name))] : [venueBars.filter(s=>(scope==="OKX"?venues[1]:[scope]).includes(s.name))]) : ["低杠杆","中等杠杆","高杠杆"].map(name=>opt.series.filter(s=>s.type==="bar" && s.name===name));
    const curves = ["多单累计清算强度","空单累计清算强度"].map(name=>opt.series.find(s=>s.name===name)?.data);
    if (!mark || !bars.flat().length || bars.flat().some(s=>s.data.length!==prices.length) || curves.some(c=>!c)) return {error:"网页序列不完整"};
    const points = prices.map((p,i)=>({price:Number(p),tiers:Array.from({length:5},(_,j)=>bars[j]?.reduce((v,s)=>v+Number(s.data[i]??0),0)??0),cumulative:(aggregate && scope!=="All")?0:Number(curves[p<mark?0:1][i]??0)}));
    return {mark,updated:+stamp,points};
})