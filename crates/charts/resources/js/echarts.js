{
  name: 'ECharts',
  ready: function () {
    return !!(window.echarts && window.echarts.init);
  },
  create: function (c) {
    var chart = window.echarts.init(c.el, c.extra.theme || null);
    chart.setOption(Object.assign({ series: c.datasets }, c.options));
    if (c.relabel) {
      chart.setOption({ xAxis: { data: c.labels } });
    }
    if (window.ResizeObserver) {
      c.store.observer = new window.ResizeObserver(function () {
        chart.resize();
      });
      c.store.observer.observe(c.el);
    }
    return chart;
  },
  update: function (chart, c) {
    var option = { series: c.datasets };
    if (c.relabel) {
      option.xAxis = { data: c.labels };
    }
    chart.setOption(option, { replaceMerge: ['series'] });
  },
  destroy: function (chart, store) {
    if (store.observer) {
      store.observer.disconnect();
    }
    chart.dispose();
  }
}
