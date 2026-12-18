(({scope,previous})=>{
        const aggregate=scope!=="Binance";
        const heading=[...document.querySelectorAll("h1,h2,h3")].find(h=>h.textContent.trim()===(aggregate?"比特币交易所清算地图":"Binance BTC/USDT 清算地图"));
        const box = heading?.parentElement?.parentElement;
        if (!heading ||
            !box?.innerText.split("\n").includes("1天") ||
            ![...box.querySelectorAll("input")].some(i=>i.value.trim()===(aggregate?"BTC":"Binance BTC/USDT 永续")))
            return {error:"请选择 CoinGlass 币安 BTC/USDT 永续 1天"};
        const el = box.querySelector("[_echarts_instance_]");
        if (!el?.querySelector("canvas")) {
            const signIn = document.body.innerText.includes("登录解锁更多内容");
            return {error:signIn ? "CoinGlass 请在软件内登录" : "CoinGlass 图表加载中"};
        }
        let node = el[Object.keys(el).find(k => k.startsWith("__reactFiber"))];
        while (node && !node.stateNode?.getEchartsInstance) node = node.return;
        const chart = node?.stateNode.getEchartsInstance();
        const option = chart?.getDom() === el && chart.getOption();
        if (!option) return {error:"CoinGlass 图表结构已变化"};
        const prices = option.xAxis?.[0]?.data;
        const find = (type,name) => option.series.find(s=>s.type===type && s.name===name)?.data;
        const venueBars=option.series.filter(s=>s.type==="bar" && s.name);
        const venues=["Binance","OKX","Bybit"];
        const others=venueBars.filter(s=>!venues.includes(s.name));
        const groups = aggregate ? (scope==="All" ? [...venues.map(n=>find("bar",n)), others.length ? prices.map((_,i)=>others.reduce((v,s)=>v+Number(s.data[i]??0),0)):undefined,undefined] : [find("bar",scope),undefined,undefined,undefined,undefined]) : [5,10,25,50,100].map(lev=>find("bar",lev+"x 杠杆"));
        const longs = find("line","累计多单清算强度");
        const shorts = find("line","累计空单清算强度");
        const markLine = option.series.flatMap(s=>s.markLine?.data??[]).find(m=>m.name==="当前价格");
        const mark = Number(markLine?.xAxis);
        if (!(mark>0) || !Array.isArray(prices) || !prices.length || prices.length>50000 ||
            !groups.some(Boolean) || [...groups.filter(Boolean),longs,shorts].some(s=>s?.length!==prices.length))
            return {error:"CoinGlass 单交易所序列不完整"};
        const points = prices.map((v,i)=>({price:Number(v),tiers:groups.map(s=>Number(s?.[i]??0)),cumulative:(aggregate&&scope!=="All")?0:Number((Number(v)<mark?longs:shorts)[i]??0)}));
        const updated=Math.floor(performance.timeOrigin);return previous===updated?{unchanged:true}:{mark,updated,points};
})