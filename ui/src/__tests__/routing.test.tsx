import { describe, expect, it } from 'vitest';
import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { App } from '../App';

function visit(path: string) {
  window.history.replaceState({}, '', path);
  return render(<App />);
}

describe('multi-window query routing', () => {
  it('renders the main shell with all six top-level tabs by default', () => {
    visit('/');
    const root = document.querySelector('[data-window="main"]');
    expect(root).not.toBeNull();
    expect(screen.getByText('NectarPilot')).toBeInTheDocument();

    for (const tab of ['gather', 'collect', 'planters', 'status', 'tools', 'settings'] as const) {
      expect(screen.getByTestId(`nav-${tab}`)).toBeInTheDocument();
    }

    // Default tab is Gather.
    expect(screen.getByRole('heading', { level: 1, name: 'Gather' })).toBeInTheDocument();
    expect(screen.getByText('Fields & Lua Patterns')).toBeInTheDocument();

    // Sidebar navigation switches tabs and updates the content.
    fireEvent.click(screen.getByTestId('nav-collect'));
    expect(screen.getByRole('heading', { level: 1, name: 'Collect' })).toBeInTheDocument();
    expect(screen.getByText('Dispensers')).toBeInTheDocument();
    expect(screen.getByText('Memory Match')).toBeInTheDocument();

    fireEvent.click(screen.getByTestId('nav-planters'));
    expect(screen.getByText('Planter Studio')).toBeInTheDocument();
    expect(screen.getByText('Interactive timeline')).toBeInTheDocument();
    expect(screen.getByText('Field × Planter matrix')).toBeInTheDocument();

    fireEvent.click(screen.getByTestId('nav-status'));
    expect(screen.getByText('Live log stream')).toBeInTheDocument();
    expect(screen.getByText('Discord webhook reports')).toBeInTheDocument();

    fireEvent.click(screen.getByTestId('nav-tools'));
    expect(screen.getByRole('tab', { name: /Auto-Jelly/ })).toBeInTheDocument();
    expect(screen.getByText('Auto Field Boost')).toBeInTheDocument();
    // Tools sub-tab navigation.
    fireEvent.click(screen.getByRole('tab', { name: /Hotbar/ }));
    expect(screen.getByText('Hotbar Scheduler')).toBeInTheDocument();
    expect(screen.getByText('Slot 7')).toBeInTheDocument();

    fireEvent.click(screen.getByTestId('nav-settings'));
    expect(screen.getByText('Hotkeys & capture mode')).toBeInTheDocument();
    expect(screen.getByRole('tab', { name: 'Networking' })).toBeInTheDocument();
  });

  it('routes ?window=dashboard to the Compact Dashboard', () => {
    visit('/?window=dashboard');
    expect(document.querySelector('[data-window="dashboard"]')).not.toBeNull();
    expect(screen.getByRole('heading', { name: 'Compact Dashboard' })).toBeInTheDocument();
    expect(screen.getByText('Nectar progress')).toBeInTheDocument();
    expect(screen.getByText('Quick toggles')).toBeInTheDocument();
    expect(screen.getByText('Bug run')).toBeInTheDocument();
    expect(screen.getByText('Dispensers')).toBeInTheDocument();
    expect(screen.getByText('Quests')).toBeInTheDocument();
    expect(screen.getByText('Honey / hour')).toBeInTheDocument();
    expect(screen.queryByTestId('nav-gather')).not.toBeInTheDocument();
    expect(screen.getAllByText('Offline Preview (Dry-Run)').length).toBeGreaterThan(0);

    // Quick toggle writes through the store.
    const gatherSwitch = screen.getByRole('switch', { name: 'AI Gather' });
    expect(gatherSwitch).toHaveAttribute('aria-checked', 'true');
    fireEvent.click(gatherSwitch);
    expect(gatherSwitch).toHaveAttribute('aria-checked', 'false');
  });

  it('routes ?window=relay to Squads & Relay Manager and approves pending joins', async () => {
    visit('/?window=relay');
    expect(document.querySelector('[data-window="relay"]')).not.toBeNull();
    expect(screen.getByRole('heading', { name: /Squads & Relay Manager/ })).toBeInTheDocument();
    expect(screen.getByTestId('relay-join-code')).toHaveTextContent('NECTAR-7F3A-92KD');
    expect(screen.getByText('Squad roles')).toBeInTheDocument();
    expect(screen.getByText('Connected members')).toBeInTheDocument();
    expect(screen.getByText('Pending approvals')).toBeInTheDocument();
    expect(screen.getByText('Ban list')).toBeInTheDocument();
    expect(screen.getByText('Field redirects')).toBeInTheDocument();
    expect(screen.getByText(/ChaCha20-Poly1305/)).toBeInTheDocument();
    expect(screen.getByText('2 pending')).toBeInTheDocument();

    // All eight squad roles are listed.
    expect(screen.getByText('Main', { selector: '.np-role-card strong' })).toBeInTheDocument();
    expect(screen.getByText('Viewer', { selector: '.np-role-card strong' })).toBeInTheDocument();

    // Approve the first pending request.
    const dewDrop = screen.getByText('DewDrop');
    const row = dewDrop.closest('li');
    expect(row).not.toBeNull();
    fireEvent.click(within(row as HTMLElement).getByRole('button', { name: /Approve/ }));

    await waitFor(() => {
      expect(screen.getByText('1 pending')).toBeInTheDocument();
    });
    expect(screen.getByText('DewDrop')).toBeInTheDocument();
  });

  it('routes ?window=studio to Profile Studio & Test Bench and steps recording ticks', async () => {
    visit('/?window=studio');
    expect(document.querySelector('[data-window="studio"]')).not.toBeNull();
    expect(screen.getByRole('heading', { name: /Profile Studio & Test Bench/ })).toBeInTheDocument();
    expect(screen.getByText('Curve editor')).toBeInTheDocument();
    expect(screen.getByText(/Token weights/)).toBeInTheDocument();
    expect(screen.getByText('Test Bench')).toBeInTheDocument();
    expect(screen.getByTestId('curve-eval-result')).toBeInTheDocument();

    const readout = screen.getByTestId('tick-readout');
    expect(readout).toHaveTextContent('Tick 11');
    fireEvent.click(screen.getByRole('button', { name: 'Next tick' }));
    await waitFor(() => {
      expect(screen.getByTestId('tick-readout')).toHaveTextContent('Tick 12');
    });
    fireEvent.click(screen.getByRole('button', { name: 'Previous tick' }));
    await waitFor(() => {
      expect(screen.getByTestId('tick-readout')).toHaveTextContent('Tick 11');
    });
    expect(screen.getByTestId('breakdown-final-score')).toBeInTheDocument();

    // Curve selector switches the edited curve.
    fireEvent.click(screen.getByRole('button', { name: 'Urgency curve' }));
    expect(screen.getAllByText(/piecewise · 5 knots/).length).toBeGreaterThan(0);
    expect(screen.getByRole('button', { name: /Knot 1 at x 0, y 0/ })).toBeInTheDocument();
  });

  it('renders an unknown-window fallback for unregistered window names', () => {
    visit('/?window=bogus');
    expect(document.querySelector('[data-window="unknown"]')).not.toBeNull();
    expect(screen.getByRole('heading', { name: 'Unknown window' })).toBeInTheDocument();
    expect(screen.getByText('bogus')).toBeInTheDocument();
    expect(screen.getByRole('link', { name: /Open NectarPilot main window/ })).toHaveAttribute('href', './');
  });
});
