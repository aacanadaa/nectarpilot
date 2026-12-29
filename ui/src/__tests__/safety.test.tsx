import { describe, expect, it } from 'vitest';
import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { App } from '../App';

function renderMain() {
  window.history.replaceState({}, '', '/');
  return render(<App />);
}

describe('offline preview & safety controls', () => {
  it('visibly shows Offline Preview (Dry-Run) and the Dry-Run safety pill', () => {
    renderMain();
    const offline = screen.getAllByText('Offline Preview (Dry-Run)');
    expect(offline.length).toBeGreaterThanOrEqual(2); // sidebar connection badge + safety bar
    expect(screen.getByTestId('safety-pill')).toHaveTextContent('Dry-Run');
    expect(screen.getByTestId('safety-pill')).not.toHaveTextContent('LIVE INPUT');
    expect(screen.getByTestId('engine-status')).toHaveTextContent('Idle');
    expect(screen.getByTestId('connection-pill')).toHaveTextContent('Offline Preview (Dry-Run)');
  });

  it('starts, pauses, and stops the engine through the control bar', async () => {
    renderMain();
    fireEvent.click(screen.getByTestId('start-btn'));
    await waitFor(() => {
      expect(screen.getByTestId('engine-status')).toHaveTextContent('Running');
    });
    expect(screen.getByTestId('start-btn')).toBeDisabled();
    expect(screen.getByTestId('stop-btn')).toBeEnabled();
    fireEvent.click(screen.getByTestId('pause-btn'));
    await waitFor(() => {
      expect(screen.getByTestId('engine-status')).toHaveTextContent('Paused');
    });
    fireEvent.click(screen.getByTestId('stop-btn'));
    await waitFor(() => {
      expect(screen.getByTestId('engine-status')).toHaveTextContent('Stopped');
    });
  });

  it('latches the kill switch via button and F8 hotkey, then resets', async () => {
    renderMain();
    fireEvent.click(screen.getByTestId('kill-switch-btn'));
    await waitFor(() => {
      expect(screen.getByTestId('engine-status')).toHaveTextContent('Kill switch latched');
    });
    expect(screen.getByTestId('start-btn')).toBeDisabled();
    expect(screen.getByTestId('reset-kill-btn')).toBeInTheDocument();
    expect(screen.getAllByText(/Kill switch latched/).length).toBeGreaterThan(0);

    fireEvent.click(screen.getByTestId('reset-kill-btn'));
    await waitFor(() => {
      expect(screen.getByTestId('engine-status')).toHaveTextContent('Idle');
    });

    fireEvent.keyDown(window, { key: 'F8' });
    await waitFor(() => {
      expect(screen.getByTestId('engine-status')).toHaveTextContent('Kill switch latched');
    });
    fireEvent.click(screen.getByTestId('reset-kill-btn'));
    await waitFor(() => {
      expect(screen.getByTestId('engine-status')).toHaveTextContent('Idle');
    });
  });

  it('requires confirmation before unlocking live input and can return to dry-run', async () => {
    renderMain();
    fireEvent.click(screen.getByTestId('nav-settings'));
    const dryRunSwitch = screen.getByRole('switch', { name: 'Dry-run capture' });
    expect(dryRunSwitch).toHaveAttribute('aria-checked', 'true');

    fireEvent.click(dryRunSwitch);
    const dialog = await screen.findByRole('dialog', { name: 'Unlock live input?' });
    // Still dry-run while the confirmation dialog is open.
    expect(screen.getByTestId('safety-pill')).toHaveTextContent('Dry-Run');

    fireEvent.click(within(dialog).getByRole('button', { name: /I understand — unlock live input/ }));
    await waitFor(() => {
      expect(screen.getByTestId('safety-pill')).toHaveTextContent('LIVE INPUT');
    });
    expect(screen.getByRole('alert')).toHaveTextContent('Live input is unlocked.');

    fireEvent.click(screen.getByRole('button', { name: 'Return to dry-run' }));
    await waitFor(() => {
      expect(screen.getByTestId('safety-pill')).toHaveTextContent('Dry-Run');
    });
    expect(screen.getByTestId('safety-pill')).not.toHaveTextContent('LIVE INPUT');
  });

  it('keeps remote control off by default and requires approval before a remote banner appears', async () => {
    renderMain();
    fireEvent.click(screen.getByTestId('nav-settings'));
    fireEvent.click(screen.getByRole('tab', { name: 'Networking' }));

    const remoteSwitch = screen.getByRole('switch', { name: 'Enable remote control' });
    expect(remoteSwitch).toHaveAttribute('aria-checked', 'false');
    fireEvent.click(remoteSwitch);

    const dialog = await screen.findByRole('dialog', { name: 'Enable remote control?' });
    fireEvent.click(within(dialog).getByRole('button', { name: /Enable with approval required/ }));

    await waitFor(() => {
      expect(screen.getByRole('switch', { name: 'Enable remote control' })).toHaveAttribute('aria-checked', 'true');
    });
    expect(screen.getByRole('switch', { name: 'Require session approval' })).toBeDisabled();

    const mapleRow = screen.getByText('MapleScout').closest('.np-remote-request');
    expect(mapleRow).not.toBeNull();
    fireEvent.click(within(mapleRow as HTMLElement).getByRole('button', { name: 'Approve view' }));

    const banner = await screen.findByTestId('remote-banner');
    expect(banner).toHaveTextContent('Remote viewing active');
    expect(banner).toHaveTextContent('MapleScout');

    fireEvent.click(within(banner).getByRole('button', { name: 'End Session' }));
    await waitFor(() => {
      expect(screen.queryByTestId('remote-banner')).not.toBeInTheDocument();
    });
  });

  it('redacts secrets in the diagnostics export preview', async () => {
    renderMain();
    fireEvent.click(screen.getByTestId('nav-settings'));
    fireEvent.click(screen.getByRole('button', { name: /Export diagnostics/ }));
    const preview = await screen.findByTestId('diagnostics-preview');
    expect(preview).toHaveTextContent('nectarpilot.diagnostics.v1');
    expect(preview.textContent ?? '').not.toMatch(/discord\.com\/api\/webhooks/);
  });
});
