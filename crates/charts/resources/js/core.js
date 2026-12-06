// The part of the page script that every chart shares. It is printed with each chart and
// defines `window.LaravelCharts` once, whichever chart comes first.
(function (window, document) {
  'use strict';
  if (window.LaravelCharts) {
    return;
  }

  var adapters = {};
  var charts = {};

  // An endpoint answers with the datasets, or with `{labels, datasets}`.
  function unpack(payload) {
    if (payload && !Array.isArray(payload) && Array.isArray(payload.datasets)) {
      return { datasets: payload.datasets, labels: Array.isArray(payload.labels) ? payload.labels : null };
    }
    return { datasets: Array.isArray(payload) ? payload : [], labels: null };
  }

  function Record(id) {
    this.id = id;
    this.chart = null;
    this.root = null;
    this.stage = null;
    this.config = null;
    this.url = null;
    this.labels = [];
    this.store = {};
    this.started = false;
    this.run = 0;
  }
  Record.prototype.update = function (payload) {
    return update(this.id, payload);
  };
  Record.prototype.refresh = function (url) {
    return refresh(this.id, url);
  };

  function emit(record, name, detail) {
    detail = detail || {};
    detail.id = record.id;
    detail.chart = record.chart;
    record.root.dispatchEvent(new CustomEvent(name, { bubbles: true, detail: detail }));
  }

  function loader(record, on) {
    var element = record.root.querySelector('[data-chart-loader]');
    if (element) {
      element.style.display = on ? 'flex' : 'none';
    }
    if (record.stage) {
      record.stage.style.visibility = on ? 'hidden' : '';
    }
  }

  function busy(record, on) {
    loader(record, on);
    record.root.setAttribute('data-chart-state', on ? 'loading' : 'ready');
  }

  function fail(record, error) {
    loader(record, false);
    record.root.setAttribute('data-chart-state', 'error');
    console.error('[laravel-charts] ' + record.id + ': ' + (error && error.message ? error.message : error));
    emit(record, 'charts:error', { error: error });
  }

  function context(record, data) {
    return {
      id: record.id,
      el: record.stage,
      type: record.config.type || null,
      labels: record.labels,
      relabel: data.labels !== null,
      datasets: data.datasets,
      options: record.config.options || {},
      extra: record.config.extra || {},
      store: record.store
    };
  }

  function request(record) {
    return window
      .fetch(record.url, { headers: { Accept: 'application/json' }, credentials: 'same-origin' })
      .then(function (response) {
        if (!response.ok) {
          throw new Error('the data endpoint answered ' + response.status);
        }
        return response.json();
      })
      .then(unpack);
  }

  function release(record) {
    if (record.chart) {
      try {
        adapters[record.config.library].destroy(record.chart, record.store);
      } catch (error) {
        // A chart whose element is already gone has nothing left to destroy.
      }
    }
    if (record.stage && record.stage.parentNode) {
      record.stage.parentNode.removeChild(record.stage);
    }
    record.chart = null;
    record.stage = null;
    record.store = {};
  }

  function draw(record, data) {
    var stage = document.createElement('div');
    stage.id = record.id + '__stage';
    stage.setAttribute('data-chart-stage', '');
    stage.style.position = 'relative';
    stage.style.width = '100%';
    stage.style.height = '100%';
    record.root.insertBefore(stage, record.root.firstChild);
    record.stage = stage;
    record.labels = data.labels || record.config.labels || [];
    record.chart = adapters[record.config.library].create(context(record, data));
    busy(record, false);
    emit(record, 'charts:ready');
  }

  function start(record) {
    var root = document.getElementById(record.id);
    if (!root) {
      // The page that held the chart is gone.
      if (record.root && !record.root.isConnected) {
        release(record);
        record.root = null;
        record.started = false;
      }
      return;
    }
    if (record.root === root && record.started) {
      return;
    }
    release(record);
    record.root = root;
    record.config = record.make();
    var adapter = adapters[record.config.library];
    if (!adapter) {
      fail(record, 'there is no adapter for ' + record.config.library);
      return;
    }
    if (!adapter.ready()) {
      if (document.readyState !== 'complete') {
        window.addEventListener('load', function () { start(record); }, { once: true });
        return;
      }
      fail(record, adapter.name + ' is not loaded: load its script before the chart script');
      return;
    }
    record.started = true;
    var run = ++record.run;
    busy(record, true);
    if (record.url) {
      request(record)
        .then(function (data) {
          if (record.run === run) {
            draw(record, data);
          }
        })
        .catch(function (error) {
          fail(record, error);
        });
      return;
    }
    try {
      draw(record, { datasets: record.config.datasets || [], labels: null });
    } catch (error) {
      fail(record, error);
    }
  }

  function mount(make) {
    var config = make();
    var record = charts[config.id] || (charts[config.id] = new Record(config.id));
    record.make = make;
    record.url = config.url || null;
    if (document.readyState === 'loading') {
      document.addEventListener('DOMContentLoaded', function () { start(record); }, { once: true });
    } else {
      start(record);
    }
  }

  function update(id, payload) {
    var record = charts[id];
    if (!record || !record.chart) {
      return false;
    }
    var data = unpack(payload);
    if (data.labels) {
      record.labels = data.labels;
    }
    var next = adapters[record.config.library].update(record.chart, context(record, data));
    if (next) {
      record.chart = next;
    }
    emit(record, 'charts:updated');
    return true;
  }

  function refresh(id, url) {
    var record = charts[id];
    if (!record || !record.root) {
      return Promise.resolve(false);
    }
    if (url) {
      record.url = url;
    }
    if (!record.url) {
      fail(record, 'the chart has no URL to load its data from');
      return Promise.resolve(false);
    }
    var run = ++record.run;
    busy(record, true);
    return request(record)
      .then(function (data) {
        if (record.run !== run) {
          return false;
        }
        if (record.chart) {
          update(id, data);
        } else {
          draw(record, data);
        }
        busy(record, false);
        return true;
      })
      .catch(function (error) {
        fail(record, error);
        return false;
      });
  }

  window.addEventListener('charts:update', function (event) {
    var detail = event.detail || {};
    if (typeof detail.id === 'string') {
      update(detail.id, detail);
    }
  });

  // A page swapped in by Turbo or Livewire keeps the script and replaces the elements.
  ['turbo:load', 'turbolinks:load', 'livewire:navigated'].forEach(function (name) {
    window.addEventListener(name, function () {
      Object.keys(charts).forEach(function (id) {
        start(charts[id]);
      });
    });
  });

  window.LaravelCharts = {
    adapters: adapters,
    adapter: function (name, adapter) {
      adapters[name] = adapter;
    },
    mount: mount,
    get: function (id) {
      return charts[id] || null;
    },
    update: update,
    refresh: refresh,
    unpack: unpack
  };
})(window, document);
