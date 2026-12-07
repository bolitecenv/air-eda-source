import { DesktopUpdates } from './DesktopUpdates';
import { mountApp } from '../mountApp';
import { ProjectApp } from '../ProjectApp';
import { LocalDashboard } from './LocalDashboard';

const projects = <ProjectApp Dashboard={LocalDashboard} />;
mountApp(window.airDesktop ? <div className="desktop-window"><DesktopUpdates />{projects}</div> : projects);
