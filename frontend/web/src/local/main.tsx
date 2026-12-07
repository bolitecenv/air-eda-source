import { DesktopUpdates } from './DesktopUpdates';
import { mountApp } from '../mountApp';
import { ProjectApp } from '../ProjectApp';
import { LocalDashboard } from './LocalDashboard';

mountApp(<><ProjectApp Dashboard={LocalDashboard} /><DesktopUpdates menuOnly /></>);
