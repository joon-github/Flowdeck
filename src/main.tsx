import { createRoot } from 'react-dom/client';
import App from './app/App';
import './styles/workspace.css';

const root = document.getElementById('root');
if (!root) throw new Error('Workspace mounting element is missing.');
createRoot(root).render(<App />);
