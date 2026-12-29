import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from 'react';
import { IpcClient, type IpcClientOptions, type StatusSnapshot } from './ipc';
import { createMockState } from './mockState';
import { StoreProvider, createStore, type PathChange, type Store } from './store';

export interface IpcContextValue {
  store: Store;
  client: IpcClient;
  status: StatusSnapshot;
  rpc: <T = unknown>(namespace: string, method: string, params?: Record<string, unknown>) => Promise<T>;
  setPath: (path: string, value: unknown) => PathChange;
  appendPath: (path: string, value: unknown) => PathChange;
  deletePath: (path: string) => PathChange;
  rollback: (change: PathChange) => PathChange;
}

const IpcContext = createContext<IpcContextValue | null>(null);

export interface IpcProviderProps {
  children?: ReactNode;
  options?: IpcClientOptions;
  /** Optional pre-seeded store (tests). */
  initialStore?: Store;
}

export function IpcProvider({ children, options, initialStore }: IpcProviderProps) {
  const [store] = useState<Store>(() => initialStore ?? createStore(createMockState()));
  const [client] = useState<IpcClient>(() => new IpcClient(store, options));
  const [status, setStatus] = useState<StatusSnapshot>(() => client.getStatusSnapshot());

  useEffect(() => {
    setStatus(client.getStatusSnapshot());
    const unsubscribe = client.onStatus((snapshot) => setStatus(snapshot));
    void client.connect();
    return () => {
      unsubscribe();
      client.dispose();
    };
  }, [client]);

  const rpc = useCallback(
    <T = unknown,>(namespace: string, method: string, params?: Record<string, unknown>) =>
      client.rpc<T>(namespace, method, params),
    [client],
  );
  const setPath = useCallback((path: string, value: unknown) => client.setPath(path, value), [client]);
  const appendPath = useCallback((path: string, value: unknown) => client.appendPath(path, value), [client]);
  const deletePath = useCallback((path: string) => client.deletePath(path), [client]);
  const rollback = useCallback((change: PathChange) => client.rollback(change), [client]);

  const value = useMemo<IpcContextValue>(
    () => ({ store, client, status, rpc, setPath, appendPath, deletePath, rollback }),
    [store, client, status, rpc, setPath, appendPath, deletePath, rollback],
  );

  return (
    <IpcContext.Provider value={value}>
      <StoreProvider store={store}>{children}</StoreProvider>
    </IpcContext.Provider>
  );
}

export function useIpc(): IpcContextValue {
  const context = useContext(IpcContext);
  if (!context) throw new Error('useIpc must be used inside <IpcProvider>');
  return context;
}
