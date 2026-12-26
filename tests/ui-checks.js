(() => {
  const fail = (message) => {
      throw new Error(`Triage UI check failed: ${message}`);
    },
    assert = (condition, message) => {
      if (!condition) fail(message);
    },
    text = (selector, root = document) => root.querySelector(selector)?.textContent.trim() || '',
    // The model the Model field names when no button carries it.
    modelDefault = () => text('#compose-model'),
    visible = (element) =>
      Boolean(
        element &&
          element.getClientRects().length &&
          getComputedStyle(element).visibility !== 'hidden',
      ),
    // Every text run in the card head stays clear of every other run. A label hidden by its color still
    // counts, because a hover rule can color it again. Each run is clipped to its part's box. A line that
    // a clamp hides is not a run.
    assertHeadTextApart = () => {
      const runs = [...document.querySelectorAll('.card-head > *')].flatMap((part) => {
        const box = part.getBoundingClientRect(),
          texts = document.createTreeWalker(part, NodeFilter.SHOW_TEXT),
          range = document.createRange(),
          found = [];
        while (texts.nextNode()) {
          range.selectNodeContents(texts.currentNode);
          for (const r of range.getClientRects())
            found.push({
              part,
              text: texts.currentNode.data.trim(),
              left: Math.max(r.left, box.left),
              right: Math.min(r.right, box.right),
              top: Math.max(r.top, box.top),
              bottom: Math.min(r.bottom, box.bottom),
            });
        }
        return found.filter((r) => r.text && r.right - r.left > 1 && r.bottom - r.top > 1);
      });
      for (const a of runs)
        for (const b of runs)
          assert(
            a.part === b.part ||
              Math.min(a.right, b.right) - Math.max(a.left, b.left) <= 1 ||
              Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) <= 1,
            `"${a.text}" draws over "${b.text}" in the card head`,
          );
    },
    // The text sits above the dock buttons or beside a single row of them. The primary shares the
    // first row, and every row starts at the same left edge.
    assertDockRows = (card) => {
      const dock = card.querySelector('.dock');
      if (!dock) return;
      const box = (e) => e.getBoundingClientRect(),
        group = dock.querySelector('.dock-group'),
        primary = dock.querySelector('.btn.primary'),
        buttons = [...dock.querySelectorAll('.btn:not(.quick-btn)')].filter(visible).map(box),
        top = Math.min(...buttons.map((b) => b.top)),
        left = Math.min(...buttons.map((b) => b.left)),
        rows = new Set(buttons.map((b) => Math.round(b.top))).size;
      assert(
        !primary || !group || Math.abs(box(primary).top - box(group.querySelector('.btn')).top) <= 1,
        'the primary action shares the first row of dock buttons',
      );
      for (const line of [...dock.querySelectorAll(':scope > :is(.quick, .quick-help)')].map(box)) {
        const above = line.bottom <= top + 1;
        assert(above || rows === 1, 'the dock text sits above the buttons or beside one row of them');
        assert(!above || Math.abs(line.left - left) <= 1, 'the dock rows start at the same left edge');
      }
      if (innerWidth <= 639 || matchMedia('(pointer: coarse)').matches)
        assert(rows <= 1, `the dock holds one row of buttons (${rows})`);
      assert(
        !group || group.scrollWidth <= group.clientWidth + 1 || getComputedStyle(group).overflowX === 'auto',
        'dock actions past the edge scroll into reach',
      );
    },
    waitFor = (predicate, message, timeout = 10000) =>
      new Promise((resolve, reject) => {
        let settled = false,
          observer,
          timer;
        const finish = (done) => {
            if (settled) return;
            settled = true;
            observer.disconnect();
            clearTimeout(timer);
            done();
          },
          check = () => {
            try {
              if (predicate()) finish(resolve);
            } catch (error) {
              finish(() => reject(error));
            }
          };
        observer = new MutationObserver(check);
        timer = setTimeout(
          () => finish(() => reject(new Error(`Timed out waiting for ${message}`))),
          timeout,
        );
        check();
        if (!settled)
          observer.observe(document.documentElement, {
            attributes: true,
            characterData: true,
            childList: true,
            subtree: true,
          });
      }),
    assertPeekLoaded = async () => {
      const dialog = document.querySelector('#peek');
      assert(dialog?.open, 'open the pane peek before running this scenario');
      await waitFor(
        () =>
          dialog.open &&
          text('#peek-state') !== 'connecting' &&
          document.querySelector('#peek-text')?.textContent !== 'Loading…',
        'loaded pane contents',
      );
      const pane = document.querySelector('#peek-text'),
        mode = document.querySelector('#peek-mode'),
        input = document.querySelector('#peek-input');
      assert(mode, 'peek mode button exists');
      assert(pane, 'pane contents exist');
      assert(input, 'peek input exists');
      return { dialog, pane, mode, input };
    },
    savePeekPreference = () => {
      try {
        return { readable: true, value: localStorage.getItem('triage-peek-mode') };
      } catch {
        return { readable: false };
      }
    },
    restorePeekPreference = (saved) => {
      if (!saved.readable) return;
      try {
        if (saved.value === null) localStorage.removeItem('triage-peek-mode');
        else localStorage.setItem('triage-peek-mode', saved.value);
      } catch {}
    },
    json = (body) =>
      Promise.resolve(
        new Response(JSON.stringify(body), { headers: { 'Content-Type': 'application/json' } }),
      ),
    keydown = (target, key) =>
      target.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true })),
    setQuery = (query) => {
      const search = document.querySelector('#picker-search');
      search.value = query;
      search.dispatchEvent(new Event('input', { bubbles: true }));
    },
    rows = () => document.querySelector('#picker-list').querySelectorAll('[role="option"]'),
    closed = (f, message) =>
      waitFor(
        () => !document.querySelector('#picker').open && f.getAttribute('aria-expanded') === 'false',
        message,
      ),
    // Advanced holds the Working directory, Thinking, Execution model and Execution effort. It starts collapsed.
    showAdvanced = (open = true) => {
      const toggle = document.querySelector('#compose-advanced-toggle');
      if ((toggle.getAttribute('aria-expanded') === 'true') !== open) toggle.click();
    },
    checkPeek = async () => {
      const { dialog, pane, mode, input } = await assertPeekLoaded(),
        initialMode = mode.textContent.trim(),
        initialPreference = savePeekPreference(),
        initialInput = input.value,
        initialScrollTop = pane.scrollTop,
        initialScrollLeft = pane.scrollLeft;
      assert(
        initialMode === 'Fit' || initialMode === 'Readable',
        'peek mode button has an unexpected label',
      );
      try {
        if (mode.textContent.trim() === 'Readable') mode.click();
        assert(mode.textContent.trim() === 'Fit', 'peek starts in Fit mode');

        const rect = dialog.getBoundingClientRect(),
          paneStyle = getComputedStyle(pane),
          fontSize = Number.parseFloat(paneStyle.fontSize),
          lineHeight = Number.parseFloat(paneStyle.lineHeight),
          content = pane.firstElementChild;
        assert(
          Math.abs(rect.left) <= 1 &&
            Math.abs(rect.top) <= 1 &&
            Math.abs(rect.width - innerWidth) <= 1 &&
            Math.abs(rect.height - innerHeight) <= 1,
          'peek dialog fills the viewport within one pixel',
        );
        assert(paneStyle.whiteSpace === 'pre', 'pane preserves exact whitespace');
        assert(
          Math.abs(lineHeight / fontSize - 1.2) < 0.02,
          'Fit mode keeps a 1.2 line-height ratio',
        );
        assert(pane.scrollWidth <= pane.clientWidth, 'Fit mode has no horizontal overflow');
        const screenText = pane.textContent,
          rows = screenText.split('\n').length - (screenText.endsWith('\n') ? 1 : 0);
        assert(
          content && content.getBoundingClientRect().height + 1 >= rows * lineHeight,
          `pane reserves height for all ${rows} rows`,
        );

        mode.click();
        assert(mode.textContent.trim() === 'Readable', 'mode button switches to Readable');
        assert(
          Math.abs(Number.parseFloat(getComputedStyle(pane).fontSize) - 12) < 0.1,
          'Readable mode uses 12px text',
        );
        const readableStyle = getComputedStyle(pane),
          screenWidth = Math.max(...screenText.split('\n').map((line) => line.length)) * 12 * 0.6;
        assert(
          ['auto', 'scroll'].includes(readableStyle.overflowX) &&
            (screenWidth <= pane.clientWidth || pane.scrollWidth > pane.clientWidth),
          'Readable mode scrolls horizontally when the screen is wider than the pane',
        );

        document.body.dispatchEvent(
          new KeyboardEvent('keydown', { key: 'f', bubbles: true, cancelable: true }),
        );
        assert(mode.textContent.trim() === 'Fit', 'f outside a text field switches back to Fit');
        assert(
          pane.scrollWidth <= pane.clientWidth,
          'keyboard Fit mode removes horizontal overflow',
        );

        const fittedFontSize = getComputedStyle(pane).fontSize;
        input.value = 'ui-check f';
        input.dispatchEvent(
          new KeyboardEvent('keydown', { key: 'f', bubbles: true, cancelable: true }),
        );
        assert(mode.textContent.trim() === 'Fit', 'f in the text field does not toggle peek mode');
        assert(
          getComputedStyle(pane).fontSize === fittedFontSize,
          'f in the text field leaves pane font size unchanged',
        );
        return { scenario: 'peek', passed: true };
      } finally {
        input.value = initialInput;
        if (dialog.open && mode.textContent.trim() !== initialMode) mode.click();
        restorePeekPreference(initialPreference);
        pane.scrollTop = initialScrollTop;
        pane.scrollLeft = initialScrollLeft;
      }
    },
    checkDimensions = async () => {
      const { dialog, pane, mode } = await assertPeekLoaded(),
        initialMode = mode.textContent.trim(),
        initialPreference = savePeekPreference(),
        initialScrollTop = pane.scrollTop,
        initialScrollLeft = pane.scrollLeft,
        nativeFetch = window.fetch;
      assert(
        innerWidth >= 1200 && innerWidth > innerHeight,
        'dimensions scenario needs a wide desktop viewport',
      );
      assert(
        initialMode === 'Fit' || initialMode === 'Readable',
        'peek mode button has an unexpected label',
      );
      let fixture = { text: '─'.repeat(243), state: 'waiting', width: 243, height: 59 },
        peekRequests = 0;
      const fixtureFetch = function (input, init) {
        const request = input instanceof Request ? input : null,
          method = (init?.method || request?.method || 'GET').toUpperCase(),
          url = new URL(request?.url || String(input), location.href);
        if (
          url.origin === location.origin &&
          method === 'GET' &&
          /^\/v1\/panes\/[^/]+\/peek$/.test(url.pathname)
        ) {
          peekRequests++;
          return Promise.resolve(
            new Response(JSON.stringify(fixture), {
              headers: { 'Content-Type': 'application/json' },
            }),
          );
        }
        return nativeFetch.call(this, input, init);
      };
      const applyFixture = async (data, fits = true) => {
        const previousRequests = peekRequests;
        fixture = data;
        await waitFor(
          () => peekRequests > previousRequests && pane.textContent === data.text,
          'pane refresh with updated dimensions',
          5000,
        );
        const lineHeight = Number.parseFloat(getComputedStyle(pane).lineHeight),
          content = pane.firstElementChild;
        assert(content, 'pane content exists after fixture refresh');
        assert(
          content.getBoundingClientRect().height + 1 >= data.height * lineHeight,
          `pane reserves height for ${data.height} rows`,
        );
        if (fits)
          assert(
            pane.scrollWidth <= pane.clientWidth,
            'Fit mode has no horizontal overflow after refresh',
          );
        return Number.parseFloat(getComputedStyle(pane).fontSize);
      };
      try {
        if (mode.textContent.trim() === 'Readable') mode.click();
        assert(mode.textContent.trim() === 'Fit', 'dimensions scenario runs in Fit mode');
        window.fetch = fixtureFetch;
        const firstFontSize = await applyFixture(fixture);
        const secondFontSize = await applyFixture({
          text: '─'.repeat(289),
          state: 'waiting',
          width: 289,
          height: 63,
        });
        assert(secondFontSize < firstFontSize, 'Fit font shrinks when pane width grows');
        const wideFontSize = await applyFixture(
          { text: '─'.repeat(1000), state: 'waiting', width: 1000, height: 63 },
          false,
        );
        assert(
          mode.textContent.trim() === 'Readable',
          'Fit mode falls back to Readable below 4px',
        );
        assert(
          Math.abs(wideFontSize - 12) < 0.1,
          'Readable fallback uses 12px text',
        );
        assert(
          pane.scrollWidth > pane.clientWidth,
          'Readable fallback exposes horizontal scrolling',
        );
        return { scenario: 'dimensions', passed: true };
      } finally {
        if (window.fetch === fixtureFetch)
          await applyFixture(
            { text: '─'.repeat(289), state: 'waiting', width: 289, height: 63 },
            false,
          );
        window.fetch = nativeFetch;
        if (dialog.open && mode.textContent.trim() !== initialMode) mode.click();
        restorePeekPreference(initialPreference);
        pane.scrollTop = initialScrollTop;
        pane.scrollLeft = initialScrollLeft;
      }
    },
    checkOffline = async () => {
      const connection = document.querySelector('#connection'),
        main = document.querySelector('#main');
      await waitFor(
        () =>
          connection?.dataset.state === 'reconnecting' && text('h2', main) === 'Daemon unreachable',
        'offline empty state',
        15000,
      );
      assert(
        connection.dataset.state === 'reconnecting',
        'offline connection state is reconnecting',
      );
      assert(visible(main.querySelector('h2')), 'Daemon unreachable is visible');
      const retry = main.querySelector('p[role="status"]');
      assert(
        visible(retry) && /retry/i.test(retry.textContent),
        'offline state shows retry status',
      );
      assert(main.querySelector('article') === null, 'offline state contains no article cards');
      return { scenario: 'offline', passed: true };
    },
    checkRecovery = async () => {
      const connection = document.querySelector('#connection'),
        main = document.querySelector('#main');
      await waitFor(
        () => connection?.dataset.state === 'connected' && Boolean(main.querySelector('article')),
        'connected inbox with a card',
        45000,
      );
      assert(text('.connection-label') === 'Connected', 'recovered connection label is Connected');
      assert(
        [...main.querySelectorAll('article')].some(visible),
        'recovered inbox displays an article card',
      );
      return { scenario: 'recovery', passed: true };
    },
    checkFindingOther = async () => {
      const main = document.querySelector('#main'),
        card = main?.querySelector('article');
      assert(
        card?.dataset.kind === 'finding',
        'open a finding card before running this scenario',
      );
      const nativeFetch = window.fetch;
      let answerRequests = 0;
      window.fetch = function (input, init) {
        const request = input instanceof Request ? input : null,
          method = (init?.method || request?.method || 'GET').toUpperCase(),
          url = new URL(request?.url || String(input), location.href);
        if (
          url.origin === location.origin &&
          method === 'POST' &&
          /^\/v1\/cards\/[^/]+\/answer$/.test(url.pathname)
        ) {
          answerRequests++;
          return Promise.resolve(
            new Response(JSON.stringify({ error: 'ui check intercepted' }), {
              status: 409,
              headers: { 'Content-Type': 'application/json' },
            }),
          );
        }
        return nativeFetch.call(this, input, init);
      };
      const step = () => main.querySelector('.question-step')?.textContent || null,
        question = step(),
        hasOther = Boolean(card.querySelector('#other-btn'));
      try {
        let form = null;
        if (question) {
          assert(hasOther, 'finding questions offer Other');
          card.querySelector('#other-btn').click();
          await waitFor(() => main.querySelector('.other-form'), 'Other to open');
          form = main.querySelector('.other-form');
          form.querySelector('button[type="submit"]').click();
          await waitFor(
            () => [...document.querySelectorAll('#toasts .toast')].some((item) => item.textContent.includes('Type an answer first.')),
            'the empty Other message',
          );
          assert(step() === question, 'an empty Other submit stays on its question');
          const input = form.querySelector('#other-text');
          input.value = 'ui-check';
          input.dispatchEvent(new Event('input', { bubbles: true }));
          form.querySelector('button[type="submit"]').click();
          await waitFor(() => step() !== question, 'the custom answer to move past its question');
        } else {
          assert(!hasOther, 'plain finding cards do not offer Other');
          document.body.dispatchEvent(
            new KeyboardEvent('keydown', { key: 'o', bubbles: true, cancelable: true }),
          );
          assert(!main.querySelector('.other-form'), 'o does not open Other on plain finding cards');
        }
        assert(answerRequests === 0, 'Other on a finding card posts no answer');
        return { scenario: 'finding-other', passed: true, question };
      } finally {
        window.fetch = nativeFetch;
        const input = main.querySelector('#other-text');
        if (input) {
          input.value = '';
          input.dispatchEvent(new Event('input', { bubbles: true }));
          input.dispatchEvent(
            new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }),
          );
        }
      }
    },
    checkHistoryRetry = async () => {
      const main = document.querySelector('#main'),
        button = document.querySelector('#btn-history'),
        dialog = document.querySelector('#history'),
        list = document.querySelector('#history-list'),
        nativeFetch = window.fetch;
      assert(
        !main.querySelector('article') &&
          main.querySelector('p[role="status"]')?.textContent.startsWith('History unavailable:'),
        'history-retry needs an empty inbox with a previous history error',
      );
      let historyRequests = 0;
      const fixtureFetch = function (input, init) {
        const request = input instanceof Request ? input : null,
          method = (init?.method || request?.method || 'GET').toUpperCase(),
          url = new URL(request?.url || String(input), location.href);
        if (url.origin === location.origin && method === 'GET' && url.pathname === '/v1/history') {
          historyRequests++;
          return Promise.resolve(
            new Response(JSON.stringify({ cards: [], today_count: 0 }), {
              headers: { 'Content-Type': 'application/json' },
            }),
          );
        }
        return nativeFetch.call(this, input, init);
      };
      try {
        window.fetch = fixtureFetch;
        button.click();
        await waitFor(
          () => historyRequests > 0 && list.textContent.includes('No handled cards in recent history.'),
          'successful history retry',
        );
        assert(
          !main.textContent.includes('History unavailable:'),
          'successful history retry clears the empty-state error',
        );
        assert(
          main.textContent.includes('0 handled today'),
          'empty state displays history after a successful retry',
        );
        return { scenario: 'history-retry', passed: true };
      } finally {
        window.fetch = nativeFetch;
        if (dialog.open) dialog.close();
      }
    },
    checkComposeStaysOnQueue = async () => {
      const dialog = document.querySelector('#compose'),
        peek = document.querySelector('#peek'),
        nativeFetch = window.fetch;
      let started = 0;
      const fixtureFetch = function (input, init) {
        const request = input instanceof Request ? input : null,
          method = (init?.method || request?.method || 'GET').toUpperCase(),
          url = new URL(request?.url || String(input), location.href);
        if (url.origin === location.origin && method === 'POST' && url.pathname === '/v1/sessions') {
          started++;
          return Promise.resolve(
            new Response(JSON.stringify({ pane: '%fixture' }), {
              headers: { 'Content-Type': 'application/json' },
            }),
          );
        }
        return nativeFetch.call(this, input, init);
      };
      try {
        window.fetch = fixtureFetch;
        document.querySelector('#btn-compose').click();
        await waitFor(() => dialog.open, 'compose dialog open');
        document.querySelector('#compose-prompt').value = 'fixture prompt';
        document.querySelector('#compose-form').requestSubmit();
        await waitFor(
          () => started === 1 && !dialog.open && text('#announcer').includes('Started · %fixture'),
          'session started announcement',
        );
        assert(text('#toasts').includes('Started · %fixture'), 'a fast launch reports the pane it started');
        await new Promise((resolve) => setTimeout(resolve, 500));
        assert(!peek.open, 'starting a session leaves the peek panel closed');
        return { scenario: 'compose-stays', passed: true };
      } finally {
        window.fetch = nativeFetch;
        if (dialog.open) dialog.close();
        if (peek.open) peek.close();
      }
    },
    checkPicker = async () => {
      const dialog = document.querySelector('#compose'),
        picker = document.querySelector('#picker'),
        search = document.querySelector('#picker-search'),
        list = document.querySelector('#picker-list'),
        nativeFetch = window.fetch;
      let posted = null;
      const fixtureFetch = function (input, init) {
          const request = input instanceof Request ? input : null,
            method = (init?.method || request?.method || 'GET').toUpperCase(),
            url = new URL(request?.url || String(input), location.href);
          if (url.origin !== location.origin) return nativeFetch.call(this, input, init);
          if (method === 'GET' && url.pathname === '/v1/models')
            return json({
              models: [
                { selector: 'fixture/alpha-1', name: 'Alpha One' },
                { selector: 'fixture/beta-2', name: 'Beta Two' },
                ...Array.from({ length: 20 }, (_, i) => ({
                  selector: `fixture/filler-${i}`,
                  name: `Filler ${i}`,
                })),
              ],
              default: 'fixture/alpha-1',
              top: ['fixture/filler-3'],
              thinking: ['low', 'high', 'max'],
              default_thinking: 'max',
            });
          if (method === 'GET' && url.pathname === '/v1/tmux-sessions')
            return json({
              sessions: ['main', 'work'],
              default: 'main',
              directories: ['/srv/fixture/a', '/srv/fixture/b'],
            });
          if (method === 'POST' && url.pathname === '/v1/sessions') {
            posted = JSON.parse(init?.body ?? 'null');
            return json({ pane: '%fixture' });
          }
          return nativeFetch.call(this, input, init);
        };
      try {
        window.fetch = fixtureFetch;
        document.querySelector('#btn-compose').click();
        await waitFor(
          () => dialog.open && modelDefault().includes('Alpha One'),
          'compose open with models loaded',
        );
        await Promise.allSettled(dialog.getAnimations({ subtree: true }).map((a) => a.finished));
        const model = document.querySelector('#compose-model');
        model.click();
        await waitFor(() => picker.open && rows().length === 23, 'model picker open with 23 rows');
        assert(text('#picker-title') === 'Model', 'picker title reads Model');
        assert(rows()[0].hasAttribute('data-current'), 'first row is the current value');
        assert(rows()[0].getAttribute('aria-selected') === 'true', 'first row starts active');
        // The sheet and the list animate in, so measure once both have settled.
        await Promise.allSettled(
          [...dialog.getAnimations({ subtree: true }), ...picker.getAnimations({ subtree: true })].map(
            (a) => a.finished,
          ),
        );
        const pickerRect = picker.getBoundingClientRect(),
          listRect = list.getBoundingClientRect(),
          modelRect = model.getBoundingClientRect();
        assert(list.scrollHeight > list.clientHeight, 'a long option list scrolls');
        assert(
          listRect.bottom <= pickerRect.bottom + 1,
          'the list stays inside the picker bottom',
        );
        if (innerWidth <= 639) {
          assert(pickerRect.left === 0, 'phone picker starts at the left edge');
          assert(Math.round(pickerRect.width) === innerWidth, 'phone picker spans the viewport width');
          assert(
            Math.abs(pickerRect.top - (window.visualViewport?.offsetTop ?? 0)) <= 1,
            'phone picker top matches the visual viewport',
          );
          assert(visible(document.querySelector('#picker .sheet-head')), 'phone picker shows its header');
          assert(rows()[1].getBoundingClientRect().height >= 44, 'phone rows are at least 44px tall');
          assert(modelRect.height >= 44, 'the field is at least 44px tall');
        } else {
          assert(!visible(document.querySelector('#picker .sheet-head')), 'desktop picker hides its header');
          assert(
            pickerRect.top >= modelRect.bottom || pickerRect.bottom <= modelRect.top,
            'desktop picker hangs off its field',
          );
        }
        setQuery('beta');
        await waitFor(() => rows().length === 2, 'beta query narrows to two rows');
        assert(text('#picker-list [role="option"]').startsWith('Use'), 'a free field offers the typed text');
        assert(rows()[1].getAttribute('aria-selected') === 'true', 'the match starts active ahead of the Use row');
        keydown(search, 'Enter');
        await closed(model, 'model picker close');
        assert(model.value === 'fixture/beta-2', 'model field holds the chosen selector');
        assert(text('#compose-model').includes('Beta Two'), 'model field shows the display name');
        assert(document.activeElement === model, 'focus returns to the field');
        showAdvanced();
        const thinking = document.querySelector('#compose-thinking');
        thinking.click();
        await waitFor(() => picker.open, 'thinking picker open');
        setQuery('turbo');
        await waitFor(() => rows().length === 0, 'turbo matches nothing');
        assert(
          !document.querySelector('#picker-empty').hidden && text('#picker-empty') === 'No match',
          'a strict field shows No match',
        );
        keydown(search, 'Enter');
        await new Promise((resolve) => setTimeout(resolve, 200));
        assert(picker.open, 'Enter with no match keeps the picker open');
        keydown(search, 'Escape');
        await closed(thinking, 'thinking picker close');
        assert(dialog.open, 'compose stays open after picker Escape');
        assert(thinking.value === '', 'thinking stays blank');
        const cwd = document.querySelector('#compose-cwd');
        cwd.click();
        await waitFor(() => picker.open && rows().length === 3, 'cwd picker open with three rows');
        setQuery('/srv/custom');
        await waitFor(() => rows().length === 1, 'typed path leaves one Use row');
        assert(rows()[0].getAttribute('aria-selected') === 'true', 'the Use row starts active');
        keydown(search, 'Enter');
        await closed(cwd, 'cwd picker close');
        cwd.click();
        await waitFor(() => picker.open, 'cwd picker reopens');
        assert(search.value === '/srv/custom', 'a typed value prefills the query');
        assert(rows()[0].hasAttribute('data-current'), 'the typed value row is current');
        keydown(search, 'Escape');
        await closed(cwd, 'cwd picker close');
        document.querySelector('#compose-prompt').value = 'fixture prompt';
        document.querySelector('#compose-form').requestSubmit();
        await waitFor(() => posted, 'session body posted');
        assert(posted.cwd === '/srv/custom', 'posted cwd is the typed path');
        assert(posted.model === 'fixture/beta-2', 'posted model is the chosen selector');
        assert(posted.thinking === null && posted.session === null, 'blank fields post null');
        document.querySelector('#btn-compose').click();
        await waitFor(() => dialog.open, 'compose reopens');
        const used = document.querySelector('#compose-model-quick [data-value="fixture/filler-3"]');
        assert(used && used.textContent === 'Filler 3', 'the most used model has a button');
        used.click();
        assert(model.value === 'fixture/filler-3', 'the button picks its model');
        assert(text('#compose-model') === 'Search', 'a model on a button leaves the field to the search');
        model.click();
        await waitFor(() => picker.open, 'model picker reopens');
        rows()[0].click();
        await closed(model, 'model reset close');
        cwd.click();
        await waitFor(() => picker.open, 'cwd picker reopens for reset');
        setQuery('');
        await waitFor(() => rows().length === 3, 'cwd rows restored');
        rows()[0].click();
        await closed(cwd, 'cwd reset close');
        assert(model.value === '' && cwd.value === '', 'Default leaves both fields blank');
        assert(
          ![...document.querySelectorAll('#compose-model-quick .seg')].some(
            (b) => b.getAttribute('aria-checked') === 'true',
          ),
          'no Model button is checked when the daemon default has none',
        );
        assert(text('#compose-model').includes('Default'), 'the Model field names the daemon default again');
        return { scenario: 'picker', passed: true };
      } finally {
        window.fetch = nativeFetch;
        if (picker.open) picker.close();
        if (dialog.open) dialog.close();
        showAdvanced(false);
      }
    },
    // A catalog read can outlive the engine choice that asked for it. An ompsdk bridge that is timing
    // out holds its answer for seconds, so an answer for one engine must never fill the model field
    // that now names another, and the field must still take it when its engine is the chosen one.
    checkModelEngine = async () => {
      const dialog = document.querySelector('#compose'),
        picker = document.querySelector('#picker'),
        engine = document.querySelector('#compose-engine'),
        model = document.querySelector('#compose-model'),
        nativeFetch = window.fetch,
        omp = {
          engine: 'omp',
          models: [
            { selector: 'fixture/omp-alpha', name: 'OMP Alpha' },
            { selector: 'fixture/omp-beta', name: 'OMP Beta' },
          ],
          default: 'fixture/omp-alpha',
          thinking: ['high'],
          default_thinking: 'high',
          execution_models: [],
        },
        ompsdk = {
          engine: 'ompsdk',
          models: [{ selector: 'ompsdk/only-model', name: 'OMPSDK Only' }],
          default: 'ompsdk/only-model',
          thinking: ['low'],
          default_thinking: 'low',
          execution_models: [],
        },
        // The ompsdk catalog answers only when the check releases it, the way a timing-out bridge
        // holds its answer while the sheet moves on.
        held = { answer: null, released: false, requested: false },
        holdOmpsdk = () =>
          new Promise((resolve) => {
            held.requested = true;
            held.answer = () => {
              held.released = true;
              resolve(json(ompsdk));
            };
            if (held.release) held.answer();
          }),
        fixtureFetch = function (input, init) {
          const request = input instanceof Request ? input : null,
            method = (init?.method || request?.method || 'GET').toUpperCase(),
            url = new URL(request?.url || String(input), location.href);
          if (url.origin !== location.origin) return nativeFetch.call(this, input, init);
          if (method === 'GET' && url.pathname === '/v1/models' && url.searchParams.get('engine') === 'ompsdk')
            return holdOmpsdk();
          if (method === 'GET' && url.pathname === '/v1/models') return json(omp);
          if (method === 'GET' && url.pathname === '/v1/tmux-sessions')
            return json({ sessions: ['main'], default: 'main', directories: ['/srv/fixture/a'] });
          return nativeFetch.call(this, input, init);
        },
        // The picker's close event waits on its exit transition, which a page that never paints
        // never runs, so these waits read the dialog's state rather than that event.
        closePicker = () => waitFor(() => !picker.open, 'model picker close'),
        // A held read changes no DOM, so the mutation-driven waitFor would never notice it.
        until = async (predicate, message) => {
          for (let i = 0; i < 200; i += 1) {
            if (predicate()) return;
            await new Promise((resolve) => setTimeout(resolve, 50));
          }
          fail(message);
        },
        chooseEngine = async (value) => {
          document.querySelector(`#compose-engine-quick [data-value="${value}"]`).click();
          // The fixture daemon runs omp, whose button stores the blank Default.
          await waitFor(() => (engine.value || 'omp') === value, `engine ${value} picked`);
        },
        listed = async () => {
          model.click();
          await waitFor(() => picker.open, 'model picker open');
          return [...rows()].map((row) => row.textContent.trim());
        };
      try {
        window.fetch = fixtureFetch;
        document.querySelector('#btn-compose').click();
        await waitFor(
          () => dialog.open && modelDefault().includes('OMP Alpha'),
          'compose open with the omp catalog',
        );
        await chooseEngine('ompsdk');
        await until(() => held.requested, 'the ompsdk catalog read starts');
        await chooseEngine('omp');
        await waitFor(
          () => modelDefault().includes('OMP Alpha'),
          'the omp catalog lands while the ompsdk read is still held',
        );
        // The ompsdk read answers now, long after the engine went back to omp.
        held.answer();
        await new Promise((resolve) => setTimeout(resolve, 300));
        assert(held.released, 'the held ompsdk catalog answered');
        const settled = await listed();
        assert(
          settled.some((row) => row.includes('OMP Beta')),
          'the omp field keeps the omp catalog after a late ompsdk answer',
        );
        assert(
          !settled.some((row) => row.includes('OMPSDK Only')),
          'a late ompsdk catalog never fills the omp model list',
        );
        keydown(document.querySelector('#picker-search'), 'Escape');
        await closePicker();
        assert(modelDefault().includes('OMP Alpha'), 'the omp field names the omp default');
        // The same held read must land when ompsdk is the engine the field names.
        held.release = true;
        await chooseEngine('ompsdk');
        await waitFor(() => modelDefault().includes('OMPSDK Only'), 'the ompsdk catalog fills the ompsdk field');
        const ompsdkRows = await listed();
        assert(
          ompsdkRows.some((row) => row.includes('OMPSDK Only')),
          'the ompsdk field offers the ompsdk catalog it asked for',
        );
        assert(
          !ompsdkRows.some((row) => row.includes('OMP Beta')),
          'the ompsdk field offers no omp models',
        );
        keydown(document.querySelector('#picker-search'), 'Escape');
        await closePicker();
        assert(engine.value === 'ompsdk', 'the engine field keeps the chosen engine');
        return { scenario: 'models', passed: true };
      } finally {
        window.fetch = nativeFetch;
        if (picker.open) picker.close();
        if (dialog.open) dialog.close();
      }
    },
    checkPlanApproval = async () => {
      await waitFor(() => document.querySelector('.card[data-kind="plan"]'), 'a plan card in the queue');
      const picker = document.querySelector('#picker'),
        field = document.querySelector('#plan-executor'),
        nativeFetch = window.fetch,
        models = [
          { selector: '@default', name: 'default role (Fixture Model)' },
          { selector: '@smol', name: 'smol role (Fixture Model)' },
        ];
      let posted = null;
      const fixtureFetch = function (input, init) {
        const request = input instanceof Request ? input : null,
          method = (init?.method || request?.method || 'GET').toUpperCase(),
          url = new URL(request?.url || String(input), location.href);
        if (url.origin !== location.origin) return nativeFetch.call(this, input, init);
        if (method === 'GET' && url.pathname === '/v1/models')
          return json({ models, execution_models: models, default: '@default', thinking: ['low'], default_thinking: 'low' });
        if (method === 'POST' && /^\/v1\/cards\/[^/]+\/answer$/.test(url.pathname)) {
          posted = JSON.parse(init?.body ?? '{}');
          return json({ ok: true });
        }
        return nativeFetch.call(this, input, init);
      };
      try {
        window.fetch = fixtureFetch;
        assert(field, 'an answerable plan card shows its Execution model field');
        field.click();
        await waitFor(() => picker.open && rows().length === 3, 'execution roles loaded in the picker');
        assert(text('#picker-title') === 'Execution model', 'picker title identifies the plan execution model');
        assert(rows()[1].textContent.includes('@default') || rows()[1].textContent.includes('default role'), 'cycle role appears after Default');
        setQuery('smol');
        await waitFor(() => rows().length === 1, 'smol role search');
        keydown(document.querySelector('#picker-search'), 'Enter');
        await closed(field, 'execution model picker closes');
        assert(field.value === '@smol', 'picker stores selected execution role');
        document.querySelector('#opt-0').click();
        await waitFor(() => posted !== null, 'approval request is posted');
        assert(posted.option === 0 && posted.executor === '@smol', 'Approve posts selected role');
        await waitFor(() => document.querySelector('#plan-executor'), 'mocked plan card returns after refresh');
        return { scenario: 'plan-approval', passed: true };
      } finally {
        window.fetch = nativeFetch;
        if (picker.open) picker.close();
      }
    },
    checkPlanInto = async () => {
      await waitFor(() => document.querySelector('.card'), 'a card in the queue');
      const compose = document.querySelector('#compose'),
        picker = document.querySelector('#picker'),
        nativeFetch = window.fetch;
      let posted = null;
      const fixtureFetch = function (input, init) {
          const request = input instanceof Request ? input : null,
            method = (init?.method || request?.method || 'GET').toUpperCase(),
            url = new URL(request?.url || String(input), location.href);
          if (url.origin !== location.origin) return nativeFetch.call(this, input, init);
          if (method === 'GET' && url.pathname === '/v1/models') {
            return json({
              engine: 'omp',
              models: [
                { selector: 'fixture/alpha-1', name: 'Alpha One' },
                { selector: 'fixture/beta-2', name: 'Beta Two' },
                ...Array.from({ length: 20 }, (_, i) => ({
                  selector: `fixture/filler-${i}`,
                  name: `Filler ${i}`,
                })),
              ],
              default: 'fixture/alpha-1',
              thinking: ['low', 'high', 'max'],
              default_thinking: 'max',
            });
          }
          if (method === 'GET' && url.pathname === '/v1/tmux-sessions')
            return json({
              sessions: ['main', 'work'],
              default: 'main',
              directories: ['/srv/fixture/a', '/srv/fixture/b'],
            });
          if (method === 'POST' && url.pathname === '/v1/sessions') {
            posted = JSON.parse(init?.body ?? 'null');
            return json({ pane: '%fixture' });
          }
          return nativeFetch.call(this, input, init);
        };
      const segmentRow = (group) =>
        group.scrollWidth <= group.clientWidth &&
        [...group.children].filter((b) => !b.hidden).every((b) => b.getClientRects().length === 1);
      try {
        window.fetch = fixtureFetch;
        document.querySelector('#compose-mode-goal').click();
        document.querySelector('#btn-compose').click();
        await waitFor(
          () => compose.open && modelDefault().includes('Alpha One'),
          'compose open with models loaded',
        );
        assert(compose.querySelector('#compose-executor-effort-pair').hidden, 'Goal hides the execution effort field');
        showAdvanced();
        document.querySelector('#compose-mode-plan-into').click();
        assert(!compose.querySelector('#compose-executor-effort-pair').hidden, 'Plan into shows the execution effort field');
        assert(/without review/.test(text('#compose-mode-help')), 'the compose help says the plan runs without review');
        assert(segmentRow(compose.querySelector('#compose-mode')), 'the three plain-session segments share one row');
        const executor = document.querySelector('#compose-executor');
        executor.click();
        await waitFor(() => picker.open, 'execution picker open');
        assert(text('#picker-title') === 'Execution model', 'picker title reads Execution model');
        assert(
          text('#picker-list [role="option"]').includes('omp smol role'),
          'the Default row names the omp smol role',
        );
        setQuery('beta');
        await waitFor(() => rows().length === 2, 'beta query narrows to two rows');
        keydown(document.querySelector('#picker-search'), 'Enter');
        await closed(executor, 'execution picker close');
        assert(executor.value === 'fixture/beta-2', 'executor holds the chosen selector');
        const effort = document.querySelector('#compose-executor-effort');
        assert(visible(effort), 'Plan into shows the execution effort field');
        effort.click();
        await waitFor(() => picker.open, 'execution effort picker open');
        assert(text('#picker-title') === 'Execution effort', 'picker title reads Execution effort');
        setQuery('high');
        await waitFor(() => rows().length === 1, 'high narrows to one effort row');
        keydown(document.querySelector('#picker-search'), 'Enter');
        await closed(effort, 'execution effort picker close');
        assert(effort.value === 'high', 'execution effort holds high');
        document.querySelector('#compose-prompt').value = 'fixture prompt';
        compose.querySelector('#compose-form').requestSubmit();
        await waitFor(() => posted, 'plan-into session body posted');
        assert(posted.mode === 'plan-into', 'posted mode is plan-into');
        assert(posted.task === 'fix', 'posted task is the chosen Fix');
        assert(!('note' in posted), 'a plain session sends no note');
        assert(posted.executor === 'fixture/beta-2', 'posted executor is the chosen selector');
        assert(posted.executor_thinking === 'high', 'posted execution effort is the chosen level');

        posted = null;
        document.querySelector('#btn-compose').click();
        await waitFor(() => compose.open, 'compose reopens');
        executor.click();
        await waitFor(() => picker.open, 'execution picker reopens');
        rows()[0].click();
        await closed(executor, 'execution reset close');
        assert(executor.value === '', 'Default resets the executor');
        await waitFor(() => modelDefault().includes('Alpha One'), 'omp models reload');
        assert(text('#compose-executor-effort').includes('high'), 'an unset execution effort names high');
        document.querySelector('#compose-mode-goal').click();
        assert(compose.querySelector('#compose-executor-effort-pair').hidden, 'Goal hides the execution effort again');
        document.querySelector('#compose-prompt').value = 'fixture prompt goal';
        compose.querySelector('#compose-form').requestSubmit();
        await waitFor(() => posted, 'goal session body posted');
        assert(posted.mode === 'goal', 'posted mode is goal');
        assert(!('executor' in posted), 'goal posts no executor key');

        document.dispatchEvent(new KeyboardEvent('keydown', { key: 'P', bubbles: true }));
        await waitFor(() => compose.open, 'the session sheet opens on P');
        showAdvanced();
        const mode = (name) => document.querySelector(`#compose-mode-${name}`);
        assert(mode('plan-into').getAttribute('aria-checked') === 'true', 'P preselects Plan into');
        assert(!document.querySelector('#compose-mode-goal').hidden, 'a card shows Goal');
        assert(!compose.querySelector('#compose-executor-effort-pair').hidden, 'Plan into shows the execution effort field on omp');
        assert(visible(document.querySelector('#compose-executor-effort')), 'Plan into shows the execution effort field on omp');
        assert(segmentRow(compose.querySelector('#compose-mode')), 'the three mode segments share one row');
        assert(segmentRow(compose.querySelector('#compose-task')), 'the five task segments share one row');
        assert(modelDefault().includes('Alpha One'), 'the Model Default names the daemon model');
        assert(text('#compose-thinking').includes('max'), 'the Thinking Default names the daemon level');
        // The sheet reads the new engine's models when it opens, so the executor default settles
        // a moment later.
        await waitFor(
          () => text('#compose-executor').includes('omp smol role'),
          'the executor Default names the default of the chosen engine',
        );
        compose.querySelector('#compose-start').scrollIntoView({ block: 'center' });
        const dialogRect = compose.getBoundingClientRect(),
          startRect = compose.querySelector('#compose-start').getBoundingClientRect();
        assert(
          startRect.bottom <= dialogRect.bottom + 1 && startRect.top >= dialogRect.top - 1,
          'the Start button stays inside the dialog',
        );
        document.querySelector('#compose-mode-goal').click();
        assert(compose.querySelector('#compose-executor-effort-pair').hidden, 'Goal hides the execution effort field');
        assert(modelDefault().includes('Alpha One'), 'Goal keeps the Model field visible');
        assert(text('#compose-thinking').includes('max'), 'Goal keeps the Thinking field visible');
        return { scenario: 'plan-into', passed: true };
      } finally {
        window.fetch = nativeFetch;
        if (picker.open) picker.close();
        if (compose.open) compose.close();
        showAdvanced(false);
      }
    },
    checkSessionDraft = async () => {
      await waitFor(() => document.querySelector('.card'), 'a card to dispatch');
      const dialog = document.querySelector('#compose'),
        form = document.querySelector('#compose-form'),
        preview = document.querySelector('#compose-image-preview'),
        note = document.querySelector('#compose-prompt'),
        cardNote = () => document.querySelector('#note'),
        mode = (name) => document.querySelector(`#compose-mode-${name}`),
        task = (name) => document.querySelector(`#compose-task-${name}`),
        press = (key) =>
          document.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true })),
        pressIn = (key, target = dialog) => target.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true })),
        type = (field, value) => {
          field.value = value;
          field.dispatchEvent(new Event('input', { bubbles: true }));
        };
      try {
        const engine = document.querySelector('#compose-engine').value,
          catalog = await (await fetch(`/v1/models${engine ? `?engine=${engine}` : ''}`)).json(),
          expected = catalog.default_mode || 'plan-into';
        press('d');
        await waitFor(() => dialog.open, 'session sheet open');
        await waitFor(() => mode(expected).getAttribute('aria-checked') === 'true', 'd opens on the engine default mode');
        assert(task('investigate').getAttribute('aria-checked') === 'true', 'd selects Investigate');
        assert(task('act').getAttribute('aria-checked') === 'false', 'Act starts unchecked');
        assert(document.querySelector('#compose-cwd-pair').hidden, 'a card hides the directory');
        assert(document.querySelector('#compose-session-pair').hidden, 'a card hides the tmux session');
        assert(document.activeElement === form, 'a card sheet opens on its options');
        task('fix').click();
        assert(task('fix').getAttribute('aria-checked') === 'true', 'Fix is selected after click');
        assert(note.value === '', 'a task never writes into the Instruction');
        task('act').click();
        assert(task('act').getAttribute('aria-checked') === 'true', 'Act is selected after click');
        assert(task('investigate').getAttribute('aria-checked') === 'false', 'Act replaces Investigate');
        pressIn('T');
        assert(document.activeElement === task('act'), 'T moves to the checked task');
        const taskKeys = [...document.querySelectorAll('#compose-task .seg:not([hidden]) kbd')].map((k) => k.textContent).join(' ');
        assert(taskKeys === 'i f a', `the tasks take the Emacs keys (${taskKeys})`);
        pressIn('f', document.activeElement);
        assert(task('fix').getAttribute('aria-checked') === 'true', 'f selects Fix');
        assert(document.activeElement === form, 'a picked task hands focus back to the options');
        pressIn('M');
        const picker = document.querySelector('#picker');
        assert(picker.open, 'M opens the Model picker with Advanced closed');
        picker.close();
        await waitFor(() => document.activeElement === form, 'the picker hands focus back to the options');
        pressIn('t');
        assert(!picker.open, 't waits for Advanced');
        pressIn('A');
        assert(!document.querySelector('#compose-advanced').hidden, 'A shows Advanced');
        pressIn('t');
        assert(picker.open, 't opens the Thinking picker');
        picker.close();
        await waitFor(() => document.activeElement === form, 'the picker hands focus back to the options');
        const shot = new DataTransfer();
        shot.items.add(new File([new Uint8Array([137, 80, 78, 71])], 'shot.png', { type: 'image/png' }));
        form.dispatchEvent(new ClipboardEvent('paste', { clipboardData: shot, bubbles: true, cancelable: true }));
        assert(!preview.hidden, 'an image pastes into the sheet from its options');
        pressIn('D');
        assert(preview.hidden, 'D drops the image');
        pressIn('Tab', form);
        assert(document.activeElement === note, 'Tab moves from the options into the Instruction');
        task('act').click();
        type(note, 'fixture instruction\nsecond line');
        pressIn('q', form);
        assert(!dialog.open, 'q closes the session sheet');
        assert(cardNote().value === 'fixture instruction second line', 'the card shows the instruction as its note');
        document.querySelector('#dispatchNew-btn').click();
        await waitFor(() => dialog.open, 'session sheet reopened from the dock');
        assert(note.value === 'fixture instruction\nsecond line', 'the instruction persists');
        assert(task('investigate').getAttribute('aria-checked') === 'true', 'Dispatch reopens on Investigate');
        dialog.close();
        type(cardNote(), 'note from the card');
        press('A');
        await waitFor(() => dialog.open, 'session sheet open from A');
        assert(task('act').getAttribute('aria-checked') === 'true', 'A selects Act');
        assert(mode(expected).getAttribute('aria-checked') === 'true', 'A keeps the engine default mode');
        assert(note.value === 'note from the card', 'the sheet opens on the card note');
        return { scenario: 'session', passed: true };
      } finally {
        if (dialog.open) dialog.close();
        if (cardNote()) type(cardNote(), '');
        showAdvanced(false);
      }
    },
    checkPortrait = async () => {
      assert(
        innerWidth <= 639 && innerHeight > innerWidth,
        'portrait scenario needs a narrow portrait viewport',
      );
      const { pane, mode } = await assertPeekLoaded(),
        hint = document.querySelector('#peek-fit-hint');
      assert(mode.textContent.trim() === 'Readable', 'portrait peek opens in Readable mode');
      assert(
        Math.abs(Number.parseFloat(getComputedStyle(pane).fontSize) - 12) < 0.1,
        'portrait Readable mode uses 12px text',
      );
      assert(pane.scrollWidth > pane.clientWidth, 'portrait peek exposes horizontal scrolling');
      const landscapeFits = Math.max(innerWidth, innerHeight) / (pane.scrollWidth / 12) >= 8;
      assert(
        landscapeFits ? !hint.hidden && visible(hint) : hint.hidden,
        landscapeFits
          ? 'portrait peek shows its landscape hint'
          : 'portrait peek hides the landscape hint when landscape would not fit either',
      );
      return { scenario: 'portrait', passed: true };
    },
    checkLandscape = async () => {
      assert(
        innerWidth > 639 && innerWidth > innerHeight,
        'landscape scenario needs a wide landscape viewport',
      );
      const { dialog, pane, mode } = await assertPeekLoaded(),
        initialMode = mode.textContent.trim(),
        initialPreference = savePeekPreference(),
        initialScrollTop = pane.scrollTop,
        initialScrollLeft = pane.scrollLeft;
      assert(
        initialMode === 'Fit' || initialMode === 'Readable',
        'peek mode button has an unexpected label',
      );
      try {
        if (mode.textContent.trim() === 'Fit') mode.click();
        mode.click();
        assert(mode.textContent.trim() === 'Fit', 'landscape mode button switches to Fit');
        assert(
          pane.scrollWidth <= pane.clientWidth,
          'landscape Fit mode has no horizontal overflow',
        );
        return { scenario: 'landscape', passed: true };
      } finally {
        if (dialog.open && mode.textContent.trim() !== initialMode) mode.click();
        restorePeekPreference(initialPreference);
        pane.scrollTop = initialScrollTop;
        pane.scrollLeft = initialScrollLeft;
      }
    },
    checkMobileCard = async () => {
      assert(innerWidth <= 639, 'mobile-card scenario needs a viewport at most 639px wide');
      await waitFor(() => document.querySelector('.card .dock'), 'a card with a dock');
      const card = document.querySelector('.card'),
        scroll = card.querySelector('.card-scroll'),
        option = card.querySelector('.option'),
        top = (e) => e.getBoundingClientRect().top + scrollY;
      assert(
        document.documentElement.scrollWidth <= innerWidth,
        'the page has no horizontal overflow',
      );
      assertHeadTextApart();
      assert(
        getComputedStyle(scroll).overflowY === 'auto' &&
          document.scrollingElement.scrollHeight <= innerHeight,
        'the card body scrolls inside the card and the page stays still',
      );
      assert(
        !option || top(option) <= innerHeight * 1.5,
        'the first option starts within one and a half screens',
      );
      // The dock is one row under its text. Actions past the edge scroll sideways.
      assertDockRows(card);
      assert(
        [...card.querySelectorAll('.dock > :not(.dock-verbs)')].every(
          (e) => e.getBoundingClientRect().bottom <= Math.min(...[...card.querySelectorAll('.dock .btn:not(.quick-btn)')].map((b) => b.getBoundingClientRect().top)) + 1,
        ),
        'every other dock line has a row of its own above the buttons',
      );
      const verbs = [...card.querySelectorAll('.dock-group .btn')].filter(visible).map((b) => b.getBoundingClientRect());
      assert(
        verbs.every((b, i) => !i || b.left - verbs[i - 1].right >= 4),
        'the dock buttons stand apart',
      );
      const cut = [...card.querySelectorAll('.block.clamp:not(.open) .block-content > .md')].filter((md) => {
        const edge = md.getBoundingClientRect().bottom,
          texts = document.createTreeWalker(md, NodeFilter.SHOW_TEXT),
          range = document.createRange();
        while (texts.nextNode()) {
          range.selectNodeContents(texts.currentNode);
          if ([...range.getClientRects()].some((r) => r.top < edge - 2 && r.bottom > edge + 2)) return true;
        }
        return false;
      });
      assert(!cut.length, 'a folded section ends on a whole line');
      if (innerHeight >= 700)
        assert(
          scroll.clientHeight >= innerHeight * 0.6,
          `the card body takes most of the screen (${scroll.clientHeight} of ${innerHeight})`,
        );
      const small = [...document.querySelectorAll('header button, .card button, .card input')]
        .filter(visible)
        .filter((e) => {
          const b = e.getBoundingClientRect();
          return b.width < 44 || b.height < 44;
        });
      assert(!small.length, `controls are at least 44px (${small.map((e) => e.id || e.className)})`);
      const more = [...card.querySelectorAll('.more')].find((m) => visible(m) && m.closest('.block'));
      if (more) {
        const p = more.closest('.block').querySelector('.block-content > .md');
        more.click();
        assert(p.scrollHeight <= p.clientHeight + 1, 'Show more reveals the whole section');
        more.click();
        assert(p.scrollHeight > p.clientHeight + 1, 'Show less clamps the section again');
      }
      return { scenario: 'mobile-card', passed: true };
    },
    checkLongTitle = async () => {
      await waitFor(() => document.querySelector('.card h2.title'), 'the card title');
      const title = document.querySelector('.card h2.title'),
        more = document.querySelector('.card .title-more');
      assert(title.scrollHeight > title.clientHeight + 1, 'the seeded long title is clamped');
      assert(more && !more.hidden && visible(more), 'Show more appears for a clamped title');
      assert(
        document.documentElement.scrollWidth <= innerWidth,
        'a long title causes no horizontal overflow',
      );
      const dock = document.querySelector('.card .dock');
      assert(dock && dock.getBoundingClientRect().top < innerHeight, 'the dock stays on screen');
      assertHeadTextApart();
      more.click();
      assert(title.scrollHeight <= title.clientHeight + 1, 'Show more reveals the whole title');
      assert(/Show less/.test(more.textContent), 'the toggle flips to Show less');
      assertHeadTextApart();
      more.click();
      assert(title.scrollHeight > title.clientHeight + 1, 'Show less clamps the title again');
      const probe = document.createElement('div');
      probe.className = 'toast';
      probe.textContent = 'Skipped · ' + 'word '.repeat(200);
      document.querySelector('#toasts').append(probe);
      const clamped = probe.clientHeight < probe.scrollHeight - 1;
      const rect = probe.getBoundingClientRect();
      assert(rect.top > innerHeight / 2, 'a toast stays clear of the title at the top of a phone screen');
      probe.remove();
      assert(clamped, 'a long toast clamps instead of covering the screen');
      return { scenario: 'long-title', passed: true };
    };
  // Every card states its outcome above the title, in the color the label carries, and the
  // title drops the prefix the daemon put on it. A card stored before the daemon wrote the
  // outcome reads it from the title prefix and its transcript refs.
  const checkCardStatus = async () => {
    await waitFor(() => document.querySelector('.card h2.title'), 'a card');
    const tones = {
        Complete: 'positive',
        'Complete, pending verification': 'positive',
        'Step left open': 'warning',
        Incomplete: 'negative',
        'No final report': 'warning',
        Reply: null,
        'Plan ready': null,
        'Waiting on you': null,
        Notice: null,
      },
      prefix = /^(Done|Agent done|Incomplete|Unreported|Plan ready): /,
      line = document.querySelector('.card .report-status'),
      prop = (name) => line?.dataset[name] || null,
      title = text('.card h2.title');
    assert(line && visible(line), 'the card states its status above the title');
    const label = line.textContent.trim();
    assert(label in tones, `the card names a known status (${label})`);
    assert(prop('tone') === tones[label], `${label} carries tone ${tones[label]} (${prop('tone')})`);
    assert(!prefix.test(title), `the title drops its status prefix (${title})`);
    assert(
      document.documentElement.scrollWidth <= innerWidth,
      'the status line causes no horizontal overflow',
    );
    return { scenario: 'card-status', passed: true, status: label, title };
  };

  // The page never scrolls at any size. The card or the empty inbox ends inside the window.
  // Closed dialogs take no room. Only the card body scrolls.
  const checkPage = async () => {
    await waitFor(() => document.querySelector('main > .card, main > .empty'), 'a card or the empty inbox');
    const root = document.scrollingElement,
      frame = document.querySelector('main > .card, main > .empty'),
      scroll = frame.querySelector('.card-scroll'),
      rendered = [...document.querySelectorAll('dialog:not([open])')].filter((d) => d.getClientRects().length);
    assert(
      root.scrollHeight <= innerHeight && root.scrollWidth <= innerWidth,
      `the page does not scroll (${root.scrollWidth}x${root.scrollHeight} in ${innerWidth}x${innerHeight})`,
    );
    assert(!rendered.length, `closed dialogs take no room (${rendered.map((d) => d.id)})`);
    assertDockRows(frame);
    // A long session name must be cut to fit the empty inbox.
    if (frame.matches('.empty'))
      assert(
        frame.scrollWidth <= frame.clientWidth,
        `the empty inbox does not scroll sideways (${frame.scrollWidth} in ${frame.clientWidth})`,
      );
    if (scroll) {
      const dock = frame.querySelector('.dock');
      assert(
        !dock || dock.getBoundingClientRect().bottom <= frame.getBoundingClientRect().bottom + 1,
        'the dock ends inside the card',
      );
      // The split card's evidence column is its first child. It must scroll with the card body.
      const evidence = scroll.classList.contains('split') && scroll.firstElementChild;
      assert(
        !evidence || getComputedStyle(evidence).overflowY === 'visible',
        'the evidence scrolls with the card body, not in a box of its own',
      );
      if (scroll.scrollHeight > scroll.clientHeight + 1) {
        const before = scroll.scrollTop;
        scroll.scrollTop = before + 40;
        const moved = scroll.scrollTop !== before;
        scroll.scrollTop = before;
        assert(moved && root.scrollTop === 0, 'a long card body scrolls inside the card');
      }
    }
    return { scenario: 'page', passed: true, frame: frame.className };
  };
  // The list above the card is one line. Its rows open over the card and leave the card body its height.
  const checkCardList = async () => {
    await waitFor(() => document.querySelector('main > .card'), 'a card');
    const panel = () => document.querySelector('.list-panel'),
      list = () => panel().querySelector('details'),
      height = () => document.querySelector('.card-scroll').clientHeight,
      next = () => document.querySelector('#next-btn:not([disabled])');
    while (!panel() && next()) next().click();
    assert(panel(), 'the queue holds a list of two or more cards');
    assert(
      panel().getBoundingClientRect().height <= 60,
      `the closed list is one line (${panel().getBoundingClientRect().height}px)`,
    );
    const before = height();
    list().querySelector('summary').click();
    await waitFor(() => list().open, 'the list to open');
    const rows = list().querySelector('.list-rows').getBoundingClientRect();
    assert(height() === before, `the open list leaves the card body its height (${before}, then ${height()})`);
    assert(
      rows.left >= 0 && rows.top >= 0 && rows.right <= innerWidth && rows.bottom <= innerHeight,
      'the open list stays inside the window',
    );
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    await waitFor(() => !list().open, 'Escape to close the list');
    const row = list().querySelector('.list-row:not([aria-current])'),
      index = [...list().querySelectorAll('.list-row')].indexOf(row);
    row.click();
    await waitFor(
      () => panel()?.querySelectorAll('.list-row')[index]?.hasAttribute('aria-current'),
      'a press on a row to show the card of that row',
    );
    return { scenario: 'card-list', passed: true };
  };
  // Touch tablets use a tighter frame. Each fact keeps its label beside its value.
  // The card body scrolls, except for code and tables. Split cards show their first option without scrolling.
  const checkTablet = async () => {
    assert(
      matchMedia('(pointer: coarse)').matches && innerWidth >= 640 && innerHeight > 480,
      'tablet scenario needs a touch viewport at least 640px wide and more than 480px tall',
    );
    await waitFor(() => document.querySelector('main > .card'), 'a card');
    const card = document.querySelector('main > .card'),
      scroll = card.querySelector('.card-scroll'),
      option = card.querySelector('.option'),
      boxed = [...scroll.querySelectorAll('*')].filter(
        (e) =>
          !e.closest('pre, .md-table') &&
          ['auto', 'scroll'].includes(getComputedStyle(e).overflowY) &&
          e.scrollHeight > e.clientHeight + 1,
      );
    assertDockRows(card);
    assert(!boxed.length, `only the card body scrolls (${boxed.map((e) => e.className)})`);
    for (const fact of card.querySelectorAll('.fact')) {
      const label = fact.querySelector('dt').getBoundingClientRect(),
        value = fact.querySelector('dd').getBoundingClientRect();
      assert(label.top < value.bottom && value.top < label.bottom, `${fact.className} reads on one line`);
    }
    for (const button of card.querySelectorAll('header button, .card button, .card input')) {
      if (!visible(button)) continue;
      const bounds = button.getBoundingClientRect();
      assert(bounds.width >= 44 && bounds.height >= 44, `${button.id || button.className} keeps a 44px touch target`);
    }
    if (option && scroll.classList.contains('split')) {
      const bounds = option.getBoundingClientRect(),
        bottom = bounds.bottom - scroll.getBoundingClientRect().top + scroll.scrollTop;
      assert(bottom <= scroll.clientHeight, 'the first option shows beside the evidence without scrolling');
    }
    return {
      scenario: 'tablet',
      passed: true,
      head: Math.round(card.querySelector('.card-head').getBoundingClientRect().height),
      body: scroll.clientHeight,
    };
  };
  // On every wide screen and touch tablet the answer rail sits beside the evidence. Options lead the recommended action.
  const checkAnswerRail = async () => {
    const touch = matchMedia('(pointer: coarse)').matches;
    assert(
      innerWidth >= 1100 || (touch && innerWidth >= 640 && innerHeight > 480),
      'answer-rail needs a window at least 1100px wide or a touch tablet at least 640px wide',
    );
    await waitFor(
      () => document.querySelector('main > .card > .card-scroll > .action-block .option'),
      'a card with an option in the answer rail',
    );
    const scroll = document.querySelector('main > .card > .card-scroll'),
      box = scroll.getBoundingClientRect(),
      evidence = scroll.querySelector(':scope > .evidence, :scope > .block'),
      rail = scroll.querySelector(':scope > .action-block').getBoundingClientRect(),
      option = scroll.querySelector(':scope > .action-block .option').getBoundingClientRect(),
      prose = scroll.querySelector(':scope > .action-block .block-content > .md');
    const evidenceBox = evidence?.getBoundingClientRect();
    if (evidenceBox) {
      assert(rail.left >= evidenceBox.right, 'the answer rail sits beside the evidence');
      assert(evidenceBox.width > 0, 'the evidence column has width');
    }
    assert(Math.abs(rail.width - 360) <= 1, `the answer rail is 360px wide (${Math.round(rail.width)})`);
    if (prose) {
      assert(option.top < prose.getBoundingClientRect().top, 'the options come before the recommended action');
    }
    assert(
      option.bottom - box.top + scroll.scrollTop <= scroll.clientHeight,
      'the first option shows without scrolling the card',
    );
    return {
      scenario: 'answer-rail',
      passed: true,
      evidence: evidenceBox ? Math.round(evidenceBox.width) : null,
      rail: Math.round(rail.width),
    };
  };


  // The session sheet's text field keeps its four rows on every screen, even when the sheet
  // scrolls. With Advanced closed, a new session and a card's Dispatch show every option without
  // scrolling on a phone window 660px tall, on a window 640px wide and 730px tall, and on a
  // sideways window 960px wide and 600px tall. Run this check at those three sizes. A window at
  // least 640px wide and 481px tall fills the window with the sheet and gives the field the height
  // the options leave, which is at least 12 lines once the window has the room. At 960px wide and
  // wider than it is tall, the options sit beside the text. On a phone, Start stays on screen and
  // the Mode and Task buttons fit the width. A card's Dispatch is checked too when the inbox shows
  // a card.
  const checkSheetText = async () => {
    await waitFor(() => document.querySelector('main > .card, main > .empty'), 'a card or the empty inbox');
    const dialog = document.querySelector('#compose'),
      form = document.querySelector('#compose-form'),
      prompt = document.querySelector('#compose-prompt'),
      primary = document.querySelector('#compose-primary'),
      filled = matchMedia('(min-width: 640px) and (min-height: 481px)').matches,
      split = filled && matchMedia('(min-width: 960px) and (orientation: landscape)').matches,
      touch = matchMedia('(pointer: coarse)').matches,
      phone = matchMedia('(max-width: 639px)').matches,
      // The shortest window whose closed sheet must not scroll, for each layout.
      fits = innerHeight >= (split ? 600 : filled ? 730 : 660),
      // The text field has spare lines to show once the window is taller than that.
      roomy = innerHeight >= (split ? 700 : 900),
      shows = (id) => visible(document.querySelector(`#compose-${id}`)),
      lines = {},
      heights = {};
    // A sheet with Advanced open scrolls for options on a short screen, so its measure skips
    // the fits-without-scrolling asserts.
    const measure = async (name, { scrolls = false } = {}) => {
      await waitFor(() => dialog.open, `the ${name} sheet`);
      await Promise.allSettled(dialog.getAnimations({ subtree: true }).map((a) => a.finished));
      const style = getComputedStyle(prompt),
        shown =
          (prompt.clientHeight - parseFloat(style.paddingTop) - parseFloat(style.paddingBottom)) /
          parseFloat(style.lineHeight),
        box = dialog.getBoundingClientRect(),
        text = prompt.getBoundingClientRect(),
        options = primary.getBoundingClientRect();
      assert(shown >= 3.9, `${name}: the text field keeps its four rows (${shown.toFixed(1)})`);
      assert(box.top >= 0 && box.bottom <= innerHeight + 1, `${name}: the sheet ends inside the window`);
      if (fits)
        assert(
          scrolls || form.scrollHeight <= form.clientHeight + 1,
          `${name}: every option shows without scrolling (${form.scrollHeight} in ${form.clientHeight})`,
        );
      if (filled) {
        assert(
          box.height >= innerHeight - 80,
          `${name}: the sheet fills the window height (${Math.round(box.height)} of ${innerHeight})`,
        );
        if (roomy) {
          // A card's sheet carries its context strip above the text, which costs the text about
          // two lines at this height.
          const spare = name === 'dispatch' ? 8 : 12;
          assert(
            scrolls || shown >= spare,
            `${name}: the text field takes the spare height (${shown.toFixed(1)} lines)`,
          );
        }
        assert(
          split ? options.left >= text.right : options.top >= text.bottom,
          `${name}: the options sit ${split ? 'beside' : 'under'} the text`,
        );
      }
      if (touch) {
        for (const button of dialog.querySelectorAll('button')) {
          if (!visible(button)) continue;
          const bounds = button.getBoundingClientRect();
          assert(
            bounds.width >= 44 && bounds.height >= 44,
            `${name}: ${button.id || button.className} keeps a 44px touch target`,
          );
        }
      }
      if (phone) {
        const start = document.querySelector('#compose-start').getBoundingClientRect();
        if (!scrolls)
          assert(start.top >= box.top && start.bottom <= box.bottom + 1, `${name}: Start shows without scrolling`);
        for (const group of dialog.querySelectorAll('.segmented'))
          assert(group.scrollWidth <= group.clientWidth + 1, `${name}: ${group.id} fits the sheet width`);
      }
      lines[name] = Math.round(shown * 10) / 10;
      heights[name] = [form.scrollHeight, form.clientHeight];
    };
    try {
      document.querySelector('#btn-compose').click();
      await measure('new session');
      assert(
        document.querySelector('#compose-advanced').hidden,
        'Advanced starts collapsed',
      );
      assert(shows('engine-quick') && shows('model'), 'the closed sheet shows Engine and Model');
      assert(
        !shows('cwd') && !shows('thinking') && !shows('executor'),
        'Working directory, Thinking and Execution model wait in Advanced',
      );
      const quick = [...document.querySelectorAll('#compose-model-quick .seg')],
        narrow = quick.find((b) => b.getBoundingClientRect().width < 84 || b.scrollWidth > b.clientWidth);
      assert(!narrow, `every Model button shows its whole name (${narrow?.textContent})`);
      assert(
        new Set(quick.map((b) => Math.round(b.getBoundingClientRect().width))).size === 1,
        'the Model buttons are equally wide',
      );
      const mode = [...document.querySelectorAll('#compose-mode .seg')].find(
        (b) => b.getAttribute('aria-checked') === 'true',
      );
      document.querySelector('#compose-mode-plan-into').click();
      await measure('plan into');
      assert(
        !shows('executor') && !shows('executor-effort'),
        'Plan into keeps the Execution model and Execution effort in Advanced',
      );
      showAdvanced();
      assert(
        shows('cwd') && shows('thinking') && shows('executor') && shows('executor-effort'),
        'Advanced shows Working directory, Thinking, Execution model and Execution effort',
      );
      await measure('plan into, advanced', { scrolls: true });
      showAdvanced(false);
      mode.click();
      dialog.close();
      const dispatch = document.querySelector('main > .card #dispatchNew-btn');
      if (dispatch) {
        dispatch.click();
        await measure('dispatch');
      }
      return { scenario: 'sheet-text', passed: true, filled, split, lines, heights };
    } finally {
      if (dialog.open) dialog.close();
      showAdvanced(false);
    }
  };

  // The on-screen keyboard shrinks the visual viewport without resizing the page. The sheet and
  // the page follow that shorter viewport. The bottom row of buttons stays above the keyboard and
  // Start stays reachable.
  const checkSheetKeyboard = async () => {
    assert(innerHeight >= 700, 'the keyboard scenario needs a window at least 700px tall');
    await waitFor(() => document.querySelector('main > .card, main > .empty'), 'a card or the empty inbox');
    const dialog = document.querySelector('#compose'),
      form = document.querySelector('#compose-form'),
      prompt = document.querySelector('#compose-prompt'),
      vv = window.visualViewport,
      typed = Math.round(innerHeight * 0.45),
      original = Object.getOwnPropertyDescriptor(vv, 'height'),
      restore = () => {
        if (original) Object.defineProperty(vv, 'height', original);
        else delete vv.height;
        vv.dispatchEvent(new Event('resize'));
      };
    try {
      assert(vv, 'the browser exposes a visual viewport');
      Object.defineProperty(vv, 'height', { configurable: true, get: () => typed });
      vv.dispatchEvent(new Event('resize'));
      document.querySelector('#btn-compose').click();
      await waitFor(
        () => dialog.open && document.documentElement.classList.contains('compact-viewport'),
        'the compact sheet',
      );
      await Promise.allSettled(dialog.getAnimations({ subtree: true }).map((a) => a.finished));
      const style = getComputedStyle(prompt),
        shown =
          (prompt.clientHeight - parseFloat(style.paddingTop) - parseFloat(style.paddingBottom)) /
          parseFloat(style.lineHeight),
        box = dialog.getBoundingClientRect(),
        body = document.body.getBoundingClientRect();
      assert(box.top >= 0 && box.bottom <= typed + 1, `the sheet ends above the keyboard (${Math.round(box.bottom)} of ${typed})`);
      assert(body.height <= typed + 1, `the page ends above the keyboard (${Math.round(body.height)} of ${typed})`);
      assert(shown >= 3.9, `the text field keeps its four rows above the keyboard (${shown.toFixed(1)})`);
      assert(form.scrollHeight > form.clientHeight, 'the sheet scrolls above the keyboard');
      form.scrollTop = form.scrollHeight;
      await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      const start = document.querySelector('#compose-start').getBoundingClientRect();
      assert(
        start.top >= 0 && start.bottom <= typed + 1,
        `Start stays reachable above the keyboard (${Math.round(start.bottom)} of ${typed})`,
      );
      for (const button of dialog.querySelectorAll('button')) {
        if (!visible(button)) continue;
        const bounds = button.getBoundingClientRect();
        assert(bounds.bottom <= typed + 1, `${button.id || button.className} stays above the keyboard`);
      }
      restore();
      await waitFor(
        () => !document.documentElement.classList.contains('compact-viewport'),
        'the full viewport to return',
      );
      return { scenario: 'sheet-keyboard', passed: true, typed, shown: Math.round(shown * 10) / 10 };
    } finally {
      restore();
      if (dialog.open) dialog.close();
    }
  };

  const checkPwa = async () => {
    await waitFor(() => document.querySelector('link[rel="manifest"]'), 'manifest link');
    assert(
      document.querySelector('link[rel="manifest"]')?.getAttribute('href') === 'manifest.webmanifest',
      'manifest link points to manifest.webmanifest',
    );
    assert(
      document.querySelector('link[rel="apple-touch-icon"]')?.getAttribute('href') === 'apple-touch-icon.png',
      'Apple touch icon points to apple-touch-icon.png',
    );
    assert('serviceWorker' in navigator, 'service workers are available');
    const registration = await navigator.serviceWorker.getRegistration();
    assert(registration, 'service worker registration exists');
    return { scenario: 'pwa', passed: true };
  };
  const checkHeader = async () => {
    const bar = document.querySelector('.bar');
    assert(visible(document.querySelector('#btn-settings')), 'the Settings button is visible');
    assert(document.documentElement.scrollWidth <= innerWidth, 'the page does not scroll sideways');
    assert(bar.scrollWidth <= bar.clientWidth, 'the header bar does not overflow');
    const filter = document.querySelector('#status-filter');
    assert(
      filter.hidden || visible(filter) || visible(document.querySelector('#count-toggle')),
      'the status filter or the button that opens it is visible',
    );
    // Visually hidden labels are 1px wide on purpose. Every other header item must show its whole content.
    for (const item of document.querySelectorAll('.bar > *, .counts > *, .bar .picker-value, .top-actions > *')) {
      if (!visible(item) || item.getBoundingClientRect().width <= 1) continue;
      assert(
        item.scrollWidth <= item.clientWidth + 1,
        `${item.id || item.className} is not clipped (${item.scrollWidth} > ${item.clientWidth})`,
      );
    }
    return { scenario: 'header', passed: true };
  };

  // Stubs the daemon's session list with 30 rows, one with a long name and one dsh row, then checks the In flight sheet.
  const checkInFlight = async () => {
    const real = window.fetch,
      long = 'A'.repeat(300),
      sessions = [
        { uri: 'tmux://pane/%6', label: 'random:6 NAME: Fix greeting', cwd: '/home/u', pane: '%6', target: 'random:6.0' },
        { uri: 'dsh://session/long', label: long, cwd: '/x' },
        ...Array.from({ length: 28 }, (_, i) => ({ uri: `dsh://session/s${i}`, label: `Session ${i}`, cwd: '/x' })),
      ];
    window.fetch = (url, opts) =>
      String(url).includes('/v1/working')
        ? Promise.resolve(new Response(JSON.stringify({ sessions }), { headers: { 'content-type': 'application/json' } }))
        : real(url, opts);
    try {
      document.dispatchEvent(new KeyboardEvent('keydown', { key: 'i', bubbles: true }));
      await waitFor(() => document.querySelector('#working')?.open && document.querySelectorAll('#working-list li').length === 30, 'the In flight sheet lists 30 sessions');
      assert(document.querySelector('#working-count').textContent === '30', 'the bar count reads 30');
      const rows = [...document.querySelectorAll('#working-list li')];
      assert(rows[1].querySelector('button') === null, 'the dsh row has no Peek button');
      assert(rows[0].querySelector('button')?.textContent === 'Peek', 'the pane row has Peek');
      const sheet = document.querySelector('#working');
      assert(sheet.scrollWidth <= sheet.clientWidth, 'the sheet does not scroll sideways');
      assert(document.documentElement.scrollWidth <= innerWidth, 'the page does not scroll sideways');
      assert(!/in flight/i.test(document.querySelector('#main').innerText), 'the home view does not mention in flight');
      document.dispatchEvent(new KeyboardEvent('keydown', { key: 'q', bubbles: true }));
      await waitFor(() => !document.querySelector('#working').open, 'the In flight sheet closes on q');
    } finally {
      window.fetch = real;
    }
    return { scenario: 'in-flight', passed: true };
  };

  // Stubs a running recap and then a finished one with long names, on a queue whose shown card names a transcript.
  const checkContext = async () => {
    const real = window.fetch,
      sheet = document.querySelector('#context'),
      body = document.querySelector('#context-body'),
      long = `/home/u/${'long-name'.repeat(40)}.jsonl`,
      facts = `## Facts\n- Session: ${long}\n\n### Failed calls\n\n- 2 × bash: \`${long}\`\n`,
      views = [
        { running: true, body: facts, error: null },
        { running: false, body: `## Recap\n### Goal\n- Ship it.\n\n## Harness findings\n- **Slow gate**: ${long}\n\n${facts}`, error: null },
      ],
      asked = [];
    await waitFor(() => document.querySelector('.dock [aria-keyshortcuts="t"]'), 'the shown card names an omp transcript');
    window.fetch = (url, opts) => {
      if (!/\/v1\/cards\/.+\/context$/.test(String(url))) return real(url, opts);
      asked.push(opts?.method || 'GET');
      return Promise.resolve(new Response(JSON.stringify(views[Math.min(asked.length, 2) - 1]), { headers: { 'content-type': 'application/json' } }));
    };
    try {
      document.dispatchEvent(new KeyboardEvent('keydown', { key: 't', bubbles: true }));
      await waitFor(() => sheet.open && body.textContent.includes('Facts'), 'the facts show first');
      assert(!body.textContent.includes('Recap'), 'the recap is still being written');
      await waitFor(() => body.textContent.includes('Harness findings'), 'the recap follows');
      assert(asked.join(' ') === 'POST GET', `one POST and then a GET (${asked.join(' ')})`);
      assert(body.scrollWidth <= body.clientWidth, 'the recap does not scroll sideways');
      assert(sheet.scrollWidth <= sheet.clientWidth, 'the sheet does not scroll sideways');
      assert(document.documentElement.scrollWidth <= innerWidth, 'the page does not scroll sideways');
      document.dispatchEvent(new KeyboardEvent('keydown', { key: 'q', bubbles: true }));
      await waitFor(() => !sheet.open, 'the Context sheet closes on q');
    } finally {
      window.fetch = real;
    }
    return { scenario: 'context', passed: true };
  };

  // Each dock button shows the key its aria names. The same label keeps that key in every slot.
  // Enter runs the primary action beside its key.
  const checkCardKeys = async () => {
    await waitFor(() => document.querySelector('.dock button'), 'a card with a dock');
    const fixed = {
        Acknowledge: 'a',
        'Acknowledge & close': 'C',
        'Plan next step': 'p',
        'Do next step': 'D',
        Dispatch: 'd',
        Skip: 's',
        Context: 't',
        Later: 'l',
        Peek: 'v',
        Jump: 'J',
        Open: 'J',
        'Request final report': 'r',
        'Restore run': 'R',
      },
      label = (button) =>
        [...button.childNodes]
          .filter((node) => !(node.nodeType === 1 && node.matches('kbd.hint')))
          .map((node) => node.textContent)
          .join('')
          .replace(/\s+/g, ' ')
          .trim(),
      shown = [];
    for (const button of document.querySelectorAll('.dock button')) {
      const hint = button.querySelector('kbd.hint');
      if (!hint || !visible(hint)) continue;
      const name = label(button),
        key = hint.textContent.trim(),
        aria = button.getAttribute('aria-keyshortcuts');
      assert(name, 'every keyed dock button has a label');
      assert(aria, `${name} advertises the key it shows`);
      assert(aria.split(' ')[0] === key, `${name} advertises ${key} (${aria})`);
      if (fixed[name]) assert(key === fixed[name], `${name} keeps ${fixed[name]}, not ${key}`);
      if (button.hasAttribute('data-primary')) assert(aria === `${key} Enter`, `the primary ${name} runs on Enter beside ${key}`);
      shown.push(`${name}=${key}`);
    }
    if (innerWidth > 639 && matchMedia('(pointer: fine)').matches)
      assert(shown.length > 0, 'a dock button shows its action key on a pointer screen');
    return { scenario: 'card-keys', passed: true, keys: shown };
  };

  // Fakes the browser's speech engines to run the scenario in any browser. The first press uses the on-device
  // engine, the second one the engine Safari offers, which has neither available() nor processLocally. Both report
  // starting, as a real engine does, so the microphone shows that it listens.
  const checkDictation = async () => {
    const NativeRecognition = window.SpeechRecognition,
      settings = document.querySelector('#settings'),
      compose = document.querySelector('#compose'),
      prompt = document.querySelector('#compose-prompt'),
      mic = document.querySelector('[data-dictate="compose-prompt"]'),
      made = [],
      safari = [],
      // What both browsers hand back: array-like lists with no iterator, so spreading one throws.
      heard = (...transcripts) =>
        Object.assign({ length: transcripts.length }, ...transcripts.map((transcript, i) => ({ [i]: { 0: { transcript }, length: 1, isFinal: true } })));
    class FakeRecognition {
      static available = async () => 'available';
      static install = async () => true;
      constructor() {
        made.push(this);
      }
      start() {
        this.onstart();
      }
      stop() {
        this.onresult({ resultIndex: 0, results: heard('dictated words') });
        this.onend();
      }
      abort() {
        this.onend();
      }
    }
    class SafariRecognition {
      constructor() {
        safari.push(this);
      }
      start() {
        this.started = (this.started ?? 0) + 1;
        this.onstart();
      }
      stop() {
        this.onend();
      }
      abort() {
        this.onend();
      }
      end() {
        this.onend();
      }
    }
    FakeRecognition.prototype.processLocally = false;
    window.SpeechRecognition = FakeRecognition;
    try {
      document.querySelector('#btn-settings').click();
      await waitFor(
        () => settings.open && document.documentElement.dataset.dictation === 'on',
        'the Settings sheet and dictation on',
      );
      for (const id of ['#dictation-dictionary', '#dictation-save'])
        assert(visible(document.querySelector(id)), `${id} is visible`);
      assert(document.documentElement.scrollWidth <= innerWidth, 'the page does not scroll sideways');
      settings.close();
      const note = document.querySelector('#note');
      if (note) {
        const beside = document.querySelector('[data-dictate="note"]').getBoundingClientRect(),
          row = note.getBoundingClientRect();
        assert(beside.width && beside.top < row.bottom && row.top < beside.bottom, 'the note microphone sits beside the note');
      }
      document.querySelector('#btn-compose').click();
      await waitFor(() => compose.open, 'the New session sheet');
      assert(visible(mic), 'the prompt has a visible microphone');
      prompt.value = 'Fix the build';
      prompt.setSelectionRange(prompt.value.length, prompt.value.length);
      mic.click();
      await waitFor(() => mic.getAttribute('aria-pressed') === 'true', 'the microphone to show it listens');
      assert(made.length === 1 && made[0].processLocally === true, 'the recognizer is told to stay on this device');
      mic.click();
      await waitFor(() => prompt.value === 'Fix the build dictated words', 'the dictated words in the prompt');
      await waitFor(() => mic.getAttribute('aria-pressed') === 'false', 'the microphone to reset');
      // Safari: only webkitSpeechRecognition, and no on-device recognition can be required.
      window.SpeechRecognition = undefined;
      window.webkitSpeechRecognition = SafariRecognition;
      document.querySelector('#btn-settings').click();
      await waitFor(
        () => settings.open && /speech service/.test(document.querySelector('#dictation-status').textContent),
        'the Settings sheet to name the browser speech service',
      );
      settings.close();
      assert(document.documentElement.dataset.dictation === 'on', 'Safari shows the microphones');
      prompt.value = 'Safari';
      prompt.setSelectionRange(prompt.value.length, prompt.value.length);
      mic.click();
      await waitFor(() => mic.getAttribute('aria-pressed') === 'true', 'the Safari microphone to show it listens');
      assert(safari.length === 1, 'the Safari recognizer starts on the press');
      assert(!('processLocally' in safari[0]), 'the Safari recognizer is not told to stay on this device');
      assert(safari[0].continuous === true, 'the Safari recognizer keeps listening');
      assert(safari[0].lang, 'the Safari recognizer is told the language');
      safari[0].onresult({ resultIndex: 0, results: heard('words') });
      await waitFor(() => prompt.value === 'Safari words', 'the Safari words in the prompt');
      safari[0].end();
      await waitFor(() => mic.getAttribute('aria-pressed') === 'false', 'Safari ending the run to reset the microphone');
      mic.click();
      await waitFor(() => safari[0].started === 2 && mic.getAttribute('aria-pressed') === 'true', 'the next press to reuse the Safari recognizer');
      assert(safari.length === 1, 'the next run reuses the Safari recognizer');
      mic.click();
      await waitFor(() => mic.getAttribute('aria-pressed') === 'false', 'the Safari microphone to stop on the press');
      return { scenario: 'dictation', passed: true };
    } finally {
      window.SpeechRecognition = NativeRecognition;
      delete window.webkitSpeechRecognition;
      prompt.value = '';
      prompt.dispatchEvent(new Event('input', { bubbles: true }));
      settings.close();
      compose.close();
    }
  };

  globalThis.checkTriage = async (scenario) => {
    if (scenario === 'peek') return checkPeek();
    if (scenario === 'dimensions') return checkDimensions();
    if (scenario === 'offline') return checkOffline();
    if (scenario === 'recovery') return checkRecovery();
    if (scenario === 'finding-other') return checkFindingOther();
    if (scenario === 'compose-stays') return checkComposeStaysOnQueue();
    if (scenario === 'picker') return checkPicker();
    if (scenario === 'models') return checkModelEngine();
    if (scenario === 'session') return checkSessionDraft();
    if (scenario === 'history-retry') return checkHistoryRetry();
    if (scenario === 'pwa') return checkPwa();
    if (scenario === 'portrait') return checkPortrait();
    if (scenario === 'landscape') return checkLandscape();
    if (scenario === 'mobile-card') return checkMobileCard();
    if (scenario === 'long-title') return checkLongTitle();
    if (scenario === 'card-status') return checkCardStatus();
    if (scenario === 'answer-rail') return checkAnswerRail();
    if (scenario === 'tablet') return checkTablet();
    if (scenario === 'sheet-text') return checkSheetText();
    if (scenario === 'sheet-keyboard') return checkSheetKeyboard();
    if (scenario === 'page') return checkPage();
    if (scenario === 'card-list') return checkCardList();
    if (scenario === 'plan-into') return checkPlanInto();
    if (scenario === 'plan-approval') return checkPlanApproval();
    if (scenario === 'header') return checkHeader();
    if (scenario === 'card-keys') return checkCardKeys();
    if (scenario === 'dictation') return checkDictation();
    if (scenario === 'in-flight') return checkInFlight();
    if (scenario === 'context') return checkContext();
    fail(`unknown scenario ${String(scenario)}`);
  };
})();
